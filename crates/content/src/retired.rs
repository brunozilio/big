use serde_json::Value;

pub const TABLE: &str = "retired.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retired {
    pub from: String,
    pub to: String,
}

pub(crate) fn read(text: &str) -> Value {
    serde_json::from_str::<Value>(text).unwrap_or_else(|_| {
        tracing::warn!(table = TABLE, "the table of retired imports does not read; no import is redirected");
        Value::Null
    })
}

pub fn parse(text: &str) -> Vec<Retired> {
    let value = read(text);
    let listed = value["imports"].as_array().cloned().unwrap_or_default();
    listed
        .iter()
        .filter_map(|entry| {
            let from = entry["from"].as_str().filter(|from| !from.is_empty())?;
            let to = entry["to"].as_str().filter(|to| !to.is_empty())?;
            Some(Retired { from: from.to_owned(), to: to.to_owned() })
        })
        .collect()
}

pub fn layers() -> Vec<String> {
    crate::layers(TABLE)
}

pub fn table() -> Vec<Retired> {
    layers().iter().flat_map(|text| parse(text)).collect()
}

pub fn resolve(
    table: &[Retired],
    candidates: &[String],
    exists: &dyn Fn(&str) -> bool,
    importer: &str,
) -> Option<String> {
    let found = candidates.iter().find(|candidate| exists(candidate));
    if let Some(found) = found {
        let kept = table.iter().find(|retired| retired.to == *found && exists(&retired.from));
        if let Some(kept) = kept {
            warned(kept, importer, "your file at the retired path is used; move it to the new one");
            return Some(kept.from.clone());
        }
        if let Some(retired) = table.iter().find(|retired| retired.from == *found) {
            warned(retired, importer, "this path is retired; import the new one");
        }
        return Some(found.clone());
    }
    let moved = candidates.iter().find_map(|candidate| table.iter().find(|retired| retired.from == *candidate));
    let moved = moved.filter(|retired| exists(&retired.to))?;
    warned(moved, importer, "this import is retired and was redirected; import the new path");
    Some(moved.to.clone())
}

fn warned(retired: &Retired, importer: &str, what: &str) {
    tracing::warn!(from = %retired.from, to = %retired.to, importer, "{what}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Vec<Retired> {
        parse(r#"{ "schema_version": 1, "imports": [{ "from": "old/a.ts", "to": "new/a.ts" }] }"#)
    }

    fn candidates(base: &str) -> Vec<String> {
        vec![base.to_owned(), format!("{base}.ts")]
    }

    #[test]
    fn an_import_of_a_retired_path_is_redirected_to_the_new_one() {
        let exists = |path: &str| path == "new/a.ts";
        assert_eq!(resolve(&table(), &candidates("old/a"), &exists, "w.ts").as_deref(), Some("new/a.ts"));
        assert_eq!(resolve(&table(), &candidates("new/a"), &exists, "w.ts").as_deref(), Some("new/a.ts"));
        assert_eq!(resolve(&table(), &candidates("gone/a"), &exists, "w.ts"), None);
    }

    #[test]
    fn a_file_the_user_kept_at_the_retired_path_still_wins() {
        let exists = |path: &str| path == "new/a.ts" || path == "old/a.ts";
        assert_eq!(resolve(&table(), &candidates("new/a"), &exists, "w.ts").as_deref(), Some("old/a.ts"));
        assert_eq!(resolve(&table(), &candidates("old/a"), &exists, "w.ts").as_deref(), Some("old/a.ts"));
    }

    #[test]
    fn the_tables_of_the_layers_add_up_and_the_highest_one_wins() {
        let base = tempfile::tempdir().expect("folder");
        let user = base.path().join("user");
        let repo = base.path().join("repo");
        std::fs::create_dir_all(&user).expect("dir");
        std::fs::create_dir_all(&repo).expect("dir");
        let entry = |from: &str, to: &str| format!(r#"{{ "from": "{from}", "to": "{to}" }}"#);
        let listed = |entries: &[String]| format!(r#"{{ "schema_version": 1, "imports": [{}] }}"#, entries.join(","));
        std::fs::write(user.join(TABLE), listed(&[entry("old/b.js", "user/b.js")])).expect("user table");
        let linked = listed(&[entry("old/a.js", "linked/a.js"), entry("old/b.js", "linked/b.js")]);
        std::fs::write(repo.join(TABLE), linked).expect("linked table");
        assert_eq!(crate::use_folder(user), Ok(()));
        assert_eq!(crate::use_links(vec![repo]), Ok(()));
        let table = super::table();
        let exists = |path: &str| path.starts_with("linked/") || path.starts_with("user/");
        let found = |base: &str| resolve(&table, &[base.to_owned()], &exists, "w.ts");
        assert_eq!(found("old/a.js").as_deref(), Some("linked/a.js"));
        assert_eq!(found("old/b.js").as_deref(), Some("user/b.js"), "the user's folder is the highest layer");
    }

    #[test]
    fn without_a_table_nothing_is_redirected() {
        let folder = tempfile::tempdir().expect("folder");
        assert_eq!(crate::use_folder(folder.path().to_path_buf()), Ok(()));
        assert_eq!(crate::use_links(Vec::<std::path::PathBuf>::new()).err(), None);
        assert_eq!((crate::shipped(TABLE), layers(), super::table()), (None, Vec::new(), Vec::new()));
    }
}
