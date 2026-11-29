use serde_json::{Value, json};

use super::{Reach, text};

pub const SPACE: &str = "content";

pub fn call(_reach: &Reach<'_>, name: &str, arguments: &Value) -> Result<Value, String> {
    match name {
        "declared" => declared(text(arguments, "folder")?, arguments.get("export").and_then(Value::as_str).unwrap_or("spec")),
        other => Err(format!("ctx.{SPACE}.{other} is not a function")),
    }
}

fn declared(folder: &str, export: &str) -> Result<Value, String> {
    let folder = if folder.ends_with('/') { folder.to_owned() } else { format!("{folder}/") };
    if folder.starts_with('/') || folder.split('/').any(|part| part == "..") {
        return Err(format!("{folder} is not a content folder"));
    }
    let home = content::folder();
    let found = content::listed(&folder).into_iter().filter(|path| {
        let rest = &path[folder.len()..];
        (rest.ends_with(".ts") || rest.ends_with(".js")) && !rest.ends_with(".d.ts") && !rest.contains('/')
    });
    let values = found.map(|path| {
        let value = content::value_in(home.as_deref(), &path, export).unwrap_or(Value::Null);
        json!({ "path": path, "value": value })
    });
    Ok(Value::Array(values.collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_content_folder_is_listed_with_each_file_s_export_and_nothing_outside_is_reached() {
        let tools = declared("tools", "spec").expect("tools");
        let bash = tools.as_array().into_iter().flatten().find(|entry| entry["path"] == "tools/Bash.ts").expect("Bash");
        assert_eq!(bash["value"]["name"], "Bash");
        assert!(tools.as_array().into_iter().flatten().all(|entry| !entry["path"].as_str().unwrap_or_default().contains("conditional/")));
        assert!(declared("../secrets", "spec").is_err() && declared("/etc", "spec").is_err());
        assert_eq!(declared("no-such-folder", "spec"), Ok(json!([])));
    }
}
