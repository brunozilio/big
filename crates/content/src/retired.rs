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

pub(crate) fn layers() -> Vec<String> {
    let shown = |bytes: &[u8]| brand::text(String::from_utf8_lossy(bytes).trim_end_matches('\n'));
    let user = crate::user_text(crate::folder().as_deref(), TABLE);
    let linked = crate::links()
        .iter()
        .filter_map(|root| crate::override_path(root, TABLE))
        .filter_map(|file| std::fs::read(file).ok())
        .map(|bytes| shown(&bytes));
    let embedded = crate::place::platform(TABLE).map(|bytes| shown(&bytes));
    user.into_iter().chain(linked).chain(embedded).collect()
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
    fn a_linked_table_adds_to_the_shipped_one_and_wins_where_they_disagree() {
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
        let shipped = parse(
            &crate::place::platform(TABLE)
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .unwrap_or_default(),
        );
        let table = super::table();
        assert!(shipped.iter().all(|retired| table.contains(retired)), "the shipped redirects stay");
        let exists = |path: &str| path.starts_with("linked/") || path.starts_with("user/");
        let found = |base: &str| resolve(&table, &[base.to_owned()], &exists, "w.ts");
        assert_eq!(found("old/a.js").as_deref(), Some("linked/a.js"));
        assert_eq!(found("old/b.js").as_deref(), Some("user/b.js"), "the user's folder is the highest layer");
    }

    #[test]
    fn the_shipped_table_redirects_only_to_paths_that_exist() {
        let text = crate::source(TABLE).expect("the table is shipped");
        assert!(read(&text)["imports"].is_array(), "the shipped table reads");
        for retired in parse(&text) {
            assert!(crate::shipped(&retired.to).is_some(), "{} points to a missing {}", retired.from, retired.to);
            assert!(crate::shipped(&retired.from).is_none(), "{} is retired but still shipped", retired.from);
        }
    }
}
