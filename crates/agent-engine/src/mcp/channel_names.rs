use domain::inbox::ChannelNames;
use serde_json::Value;

const EXPORT: &str = "default";

fn folder() -> String {
    let named = brand::mcp_channel::DECLARATIONS.trim().trim_matches('/');
    format!("{named}/")
}

pub fn parse(declared: &Value) -> Option<ChannelNames> {
    let names: ChannelNames = serde_json::from_value(declared.clone()).ok()?;
    let trimmed = ChannelNames {
        capability: names.capability.trim().to_owned(),
        method: names.method.trim().to_owned(),
        permission_capability: names.permission_capability.trim().to_owned(),
        permission_request: names.permission_request.trim().to_owned(),
        permission_answer: names.permission_answer.trim().to_owned(),
    };
    trimmed.usable().then_some(trimmed)
}

pub fn with_declared(declared: impl IntoIterator<Item = Value>) -> Vec<ChannelNames> {
    let mut known = vec![ChannelNames::neutral()];
    for names in declared.into_iter().filter_map(|value| parse(&value)) {
        if !known.iter().any(|kept| kept.capability == names.capability) {
            known.push(names);
        }
    }
    known
}

pub fn known() -> Vec<ChannelNames> {
    let folder = folder();
    let mut paths: Vec<&str> = content::builtin_files(&folder)
        .into_iter()
        .map(|(path, _)| path)
        .filter(|path| path.ends_with(".ts") || path.ends_with(".js"))
        .collect();
    paths.sort_unstable();
    paths.dedup();
    with_declared(paths.into_iter().filter_map(|path| {
        let found = content::value(path, EXPORT);
        if found.is_none() {
            tracing::warn!(path, "an MCP channel declaration does not load; its names are left out");
        }
        found
    }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_neutral_names_come_first_and_content_adds_the_ones_it_speaks() {
        let declared = json!({
            "capability": " acme/channel ",
            "method": "notifications/acme/channel",
            "permissionCapability": "acme/channel/permission",
            "permissionRequest": "notifications/acme/channel/permission_request",
            "permissionAnswer": "notifications/acme/channel/permission",
        });
        let known = with_declared([declared.clone(), declared, json!({ "capability": "x" }), json!("nope")]);
        assert_eq!(known.len(), 2);
        assert_eq!(known[0], ChannelNames::neutral());
        assert_eq!(
            (known[1].capability.as_str(), known[1].method.as_str()),
            ("acme/channel", "notifications/acme/channel")
        );
        assert_eq!(known[1].permission_answer, "notifications/acme/channel/permission");
        let plain = parse(&json!({ "capability": "b/channel", "method": "notifications/b/channel" })).expect("names");
        assert!(plain.permission_capability.is_empty());
    }

    #[test]
    fn without_declarations_only_the_neutral_names_are_known() {
        assert_eq!(known().first(), Some(&ChannelNames::neutral()));
        assert!(known().iter().all(ChannelNames::usable));
    }
}
