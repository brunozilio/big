use domain::connection::Capability;
use serde::Deserialize;
use serde_json::Value;

use crate::descriptor::{ActionSpec, Offered};

#[derive(Debug, Default, Deserialize)]
struct Declares {
    #[serde(default)]
    capabilities: Option<Vec<String>>,
    #[serde(default)]
    actions: Option<Vec<ActionSpec>>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Ways {
    main: Offered,
    alternatives: Vec<(String, Offered)>,
}

impl Ways {
    pub(super) fn offered(&self, method: Option<&str>) -> Offered {
        let chosen = method.and_then(|method| self.alternatives.iter().find(|(key, _)| key == method));
        chosen.map_or(&self.main, |(_, offered)| offered).clone()
    }
}

#[derive(Debug)]
pub(super) struct Resolved {
    pub(super) ways: Ways,
    pub(super) capabilities: Vec<Capability>,
    pub(super) actions: Vec<ActionSpec>,
}

fn declared_of(key: &str, way: &str, value: &Value) -> Result<Declares, String> {
    if !value.is_object() {
        return Ok(Declares::default());
    }
    serde_json::from_value(value.clone())
        .map_err(|error| format!("{key}: the capabilities or actions of the sign-in `{way}` are not valid: {error}"))
}

struct Union<'a> {
    capabilities: &'a [Capability],
    actions: &'a [ActionSpec],
    all_capabilities: Vec<Capability>,
    all_actions: Vec<ActionSpec>,
}

impl Union<'_> {
    fn way(&mut self, declares: Declares) -> Offered {
        let capabilities = declares.capabilities.map_or_else(
            || self.capabilities.to_vec(),
            |names| names.iter().map(|name| Capability::from(name.as_str())).collect(),
        );
        let actions = declares.actions.unwrap_or_else(|| self.actions.to_vec());
        for capability in &capabilities {
            if !self.all_capabilities.contains(capability) {
                self.all_capabilities.push(capability.clone());
            }
        }
        for action in &actions {
            if self.all_actions.iter().all(|known| known.name != action.name) {
                self.all_actions.push(action.clone());
            }
        }
        Offered::of(&capabilities, &actions)
    }
}

pub(super) fn resolve(
    key: &str,
    capabilities: &[Capability],
    actions: &[ActionSpec],
    auth: &Value,
    alternatives: &Value,
) -> Result<Resolved, String> {
    let mut union = Union { capabilities, actions, all_capabilities: Vec::new(), all_actions: Vec::new() };
    let main = union.way(declared_of(key, "main", auth)?);
    let mut listed = Vec::new();
    for alternate in alternatives.as_array().into_iter().flatten() {
        let Some(way) = alternate["key"].as_str() else { continue };
        listed.push((way.to_owned(), union.way(declared_of(key, way, alternate)?)));
    }
    Ok(Resolved {
        ways: Ways { main, alternatives: listed },
        capabilities: union.all_capabilities,
        actions: union.all_actions,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn looked() -> domain::operation::Profile {
        use domain::operation::{Kind, Profile, Reversible, Risk};
        Profile::new(vec![Kind::Read], Risk::Low, Reversible::Yes, false, false)
    }

    #[test]
    fn a_way_without_its_own_declaration_keeps_the_connector_s_and_the_union_lists_them_all() {
        let defaults = [ActionSpec::read("mcp.tools", json!({}), json!({}), looked())];
        let search = serde_json::to_value(ActionSpec::read("observability.search", json!({}), json!({}), looked()));
        let alternatives = json!([
            { "key": "access_token", "capabilities": ["observability"], "actions": [search.unwrap_or_default()] },
            { "key": "other" },
        ]);
        let resolved =
            resolve("dd", &[Capability::from("mcp")], &defaults, &json!({ "kind": "loopback" }), &alternatives);
        let resolved = resolved.expect("resolved");
        assert_eq!(resolved.capabilities, [Capability::from("mcp"), Capability::from("observability")]);
        let names: Vec<&str> = resolved.actions.iter().map(|action| action.name.as_str()).collect();
        assert_eq!(names, ["mcp.tools", "observability.search"]);
        assert_eq!(resolved.ways.offered(None).names(), ["mcp.tools"]);
        assert_eq!(resolved.ways.offered(Some("access_token")).names(), ["observability.search"]);
        assert_eq!(resolved.ways.offered(Some("access_token")).capabilities, [Capability::from("observability")]);
        assert_eq!(resolved.ways.offered(Some("other")).names(), ["mcp.tools"]);
        assert_eq!(resolved.ways.offered(Some("gone")).names(), ["mcp.tools"]);
    }

    #[test]
    fn the_main_sign_in_may_declare_its_own_and_a_broken_declaration_is_refused() {
        let auth = json!({ "kind": "loopback", "capabilities": ["tests"], "actions": [] });
        let resolved = resolve("z", &[Capability::from("tests")], &[], &auth, &Value::Null).expect("resolved");
        assert!(resolved.ways.offered(None).actions.is_empty());
        let broken = json!([{ "key": "t", "capabilities": "tests" }]);
        assert!(resolve("z", &[], &[], &Value::Null, &broken).is_err_and(|error| error.contains("`t`")));
    }

    #[test]
    fn two_ways_may_give_the_same_action_their_own_schema() {
        let rest = ActionSpec::read("tests.run", json!({ "type": "object", "required": ["cycle"] }), json!({}), looked());
        let alternatives = json!([{ "key": "rest", "actions": [serde_json::to_value(&rest).unwrap_or_default()] }]);
        let main = [ActionSpec::read("tests.run", json!({ "type": "object" }), json!({}), looked())];
        let resolved = resolve("z", &[Capability::from("tests")], &main, &Value::Null, &alternatives).expect("resolved");
        let required = |method| resolved.ways.offered(method).action("tests.run").map(|spec| spec.input_schema["required"].clone());
        assert_eq!(required(Some("rest")), Some(json!(["cycle"])));
        assert_eq!(required(None), Some(Value::Null));
        assert_eq!(resolved.actions.len(), 1);
    }
}
