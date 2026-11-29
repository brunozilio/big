use domain::workflow::{Found, Output, WorkItem, text};
use serde_json::{Value, json};

use crate::item_view::{Known, listed_sources};
use crate::marks::{reference, serving};

fn origin(known: &Known<'_>, output: &Output, item: Option<&WorkItem>) -> Value {
    let (Some(kind), Some(via)) = (output.source.as_deref(), output.via.as_deref()) else { return Value::Null };
    let listed = listed_sources(item);
    let Some(source) = listed.iter().find(|source| source["kind"] == kind) else { return Value::Null };
    let key = text(&source["subject"]).unwrap_or_default();
    let chosen = source["connection"].as_str().and_then(|id| known.connections.iter().find(|record| record.id == id));
    let Some(record) = chosen.or_else(|| serving(known.connections, via)) else { return Value::Null };
    let mut value = reference(known.descriptors, record, &key, None);
    value["kind"] = json!(output.kind);
    value["done"] = json!(false);
    value
}

fn external(known: &Known<'_>, output: &Output, found: &Found) -> Value {
    let Some(record) = output.via.as_deref().and_then(|via| serving(known.connections, via)) else {
        return Value::Null;
    };
    let mut value = reference(known.descriptors, record, &found.key, found.url.as_deref());
    value["kind"] = json!(output.kind);
    value["done"] = json!(found.done);
    value
}

pub fn output(known: &Known<'_>, item: Option<&WorkItem>) -> Value {
    let Some(output) = known.output else { return Value::Null };
    match item.and_then(|item| output.found(&item.steps)) {
        Some(found) => external(known, output, &found),
        None => origin(known, output, item),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::view_fixtures::{finished, known, ran, record};

    #[test]
    fn a_declared_external_kind_shows_as_the_output_of_the_connection_that_serves_it() {
        let declared =
            json!({ "kind": "change", "key": "ref", "done": { "closed": true }, "source": "opened", "via": "host" });
        let shape = Output::read(&declared).ok().flatten();
        let connections = [record("c-host", "forge", "host")];
        let known = known(&connections, shape.as_ref());
        let steps = vec![
            ran("open", json!({ "ref": "o/r#7", "url": "https://x/7" })),
            ran("close", json!({ "ref": "o/r#7", "closed": true })),
        ];
        let shown = output(&known, Some(&finished(steps, None)));
        assert_eq!(
            (shown["key"].clone(), shown["url"].clone(), shown["done"].clone(), shown["kind"].clone()),
            (json!("o/r#7"), json!("https://x/7"), json!(true), json!("change"))
        );
        let started = WorkItem {
            input: json!({ "sources": [{ "kind": "opened", "connection": "c-host", "subject": "o/r#3" }] }),
            ..WorkItem::default()
        };
        assert_eq!(output(&known, Some(&started))["key"], "o/r#3");
    }

    #[test]
    fn a_kind_without_a_connection_or_a_workflow_without_output_shows_no_output() {
        let declared = Output::read(&json!({ "kind": "report" })).ok().flatten();
        let connections = [record("c-host", "forge", "host")];
        let item = finished(vec![ran("write", json!({ "report": "parecer.pdf" }))], None);
        assert_eq!(output(&known(&connections, declared.as_ref()), Some(&item)), Value::Null);
        assert_eq!(output(&known(&connections, None), Some(&item)), Value::Null);
    }
}
