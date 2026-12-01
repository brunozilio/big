use std::path::{Path, PathBuf};

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/content.rs"));
}

mod base;
#[cfg(test)]
mod bridge_tests;
#[cfg(test)]
mod bundle;
pub mod config;
pub mod declarations;
mod edit;
pub mod generation;
#[cfg(test)]
mod graph_tests;
mod graphs;
pub mod homes;
mod install;
pub mod library;
mod modules;
pub mod moved;
mod place;
mod render;
#[cfg(test)]
mod render_graph_tests;
pub mod retired;
pub mod schema;
mod scopes;
mod shelf;
#[cfg(test)]
mod sdk_tests;
#[cfg(test)]
mod steps_tests;
pub mod workflow_run;
#[cfg(test)]
mod workflow_run_conformance;

pub use edit::{Origin, change, editable, editing_root, origin, place_in, revision, write};
pub use shelf::{Edit, Refused, Shelf, edited_in, keep_edits};
pub use install::{CACHE, Installed, MANIFEST, install_files, install_once};
pub use graphs::modules_from;
pub use scopes::{
    Roots, layer_base, layer_candidates, layer_tables, scope_of, scoped, scoped_modules, script_candidates,
    unscoped,
};
pub use modules::{
    Source, Walk, bytes_in, exported_with, exports_with, listed, listed_in, modules, modules_at, modules_in,
    modules_with, normalized, package, sdk_path, shared_path,
};
pub use base::repository_roots;
pub use place::{
    Layer, Mode, folder, home, installs, is_linked, linked_files, linked_layers, linked_roots, links, live_root, mode, relink, base_layers, shipped, skill_folders, skills, use_folder, use_links,
};

pub use render::{LIMIT, call, call_in, exports, layer_results, layer_values, render, render_export, render_export_in, render_in, value, value_in};

pub fn brand() -> serde_json::Value {
    serde_json::json!({
        "NAME": brand::NAME, "COMMAND": brand::COMMAND, "DIR": brand::DIR,
        "INSTRUCTIONS": brand::INSTRUCTIONS, "ENV": brand::ENV,
    })
}

pub fn with_brand(data: &serde_json::Value) -> serde_json::Value {
    let mut data = match data {
        serde_json::Value::Object(fields) => serde_json::Value::Object(fields.clone()),
        _ => serde_json::json!({}),
    };
    if data.get("brand").is_none() {
        data["brand"] = brand();
    }
    data
}

pub const SDK: &str = "sdk";

pub fn hash() -> u64 {
    embedded::HASH
}

pub fn builtin(path: &str) -> Option<std::borrow::Cow<'static, [u8]>> {
    base::files().get(path).cloned()
}

pub fn builtin_paths() -> Vec<&'static str> {
    base::files().keys().copied().collect()
}

pub fn builtin_files(prefix: &str) -> Vec<(&'static str, std::borrow::Cow<'static, [u8]>)> {
    let named = paths().into_iter().filter(|file| file.starts_with(prefix));
    named.filter_map(|file| shipped(file).map(|bytes| (file, bytes))).collect()
}

pub fn base_files() -> Vec<(&'static str, std::borrow::Cow<'static, [u8]>)> {
    let named = builtin_paths().into_iter();
    named.filter_map(|file| place::platform(file).map(|bytes| (file, bytes))).collect()
}

pub fn sdk_installed() -> bool {
    builtin("sdk/index.js").is_some() || shipped("sdk/index.js").is_some()
}

pub fn content_installed() -> bool {
    paths().iter().any(|path| path.starts_with("tools/"))
}

pub fn missing(part: &str) -> String {
    format!("{part} is not installed (`{} sdk install <repository> --path {part} --name {part}`)", brand::COMMAND)
}

pub const CONTENT: &str = "content";

pub fn override_path(folder: &Path, path: &str) -> Option<PathBuf> {
    let relative = Path::new(path);
    let plain = relative.components().all(|part| matches!(part, std::path::Component::Normal(_)));
    plain.then(|| folder.join(relative))
}

pub fn user_text(folder: Option<&Path>, path: &str) -> Option<String> {
    let folder = folder?;
    let bytes = std::fs::read(override_path(folder, path)?).ok()?;
    if install::untouched(folder, path, &bytes) {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    Some(brand::text(text.trim_end_matches('\n')))
}

pub fn source(path: &str) -> Option<String> {
    user_text(folder().as_deref(), path).or_else(|| builtin_text(path))
}

pub fn layers(path: &str) -> Vec<String> {
    let shown = |bytes: &[u8]| brand::text(String::from_utf8_lossy(bytes).trim_end_matches('\n'));
    let user = user_text(folder().as_deref(), path);
    let linked = linked_layers()
        .iter()
        .filter_map(|layer| layer.file(path))
        .filter_map(|file| std::fs::read(file).ok())
        .map(|bytes| shown(&bytes));
    let embedded = place::platform(path).map(|bytes| shown(&bytes));
    user.into_iter().chain(linked).chain(embedded).collect()
}

pub const NOTES: &str = "{{NOTES}}";

pub fn noted(text: &str, path: &str) -> String {
    let notes = layers(path).into_iter().rev().map(|note| note.trim().to_owned()).filter(|note| !note.is_empty());
    let notes = notes.collect::<Vec<String>>().join("\n\n");
    if text.contains(NOTES) {
        return text.replacen(NOTES, &notes, 1);
    }
    if notes.is_empty() { text.to_owned() } else { format!("{text}\n\n{notes}") }
}

pub fn builtin_text(path: &str) -> Option<String> {
    shipped(path).map(|bytes| brand::text(String::from_utf8_lossy(&bytes).trim_end_matches('\n')))
}

pub fn text_in(folder: Option<&Path>, path: &str) -> String {
    let overridden =
        folder.and_then(|folder| override_path(folder, path)).and_then(|file| std::fs::read_to_string(file).ok());
    let raw = overridden
        .unwrap_or_else(|| shipped(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default());
    brand::text(raw.trim_end_matches('\n'))
}

pub fn text(path: &str) -> String {
    if path.ends_with(".js") {
        return render(path, &with_brand(&serde_json::Value::Null));
    }
    text_in(folder().as_deref(), path)
}

pub fn disabled(path: &str) -> bool {
    embedded::DISABLED.iter().any(|item| path.strip_prefix(item).is_some_and(|rest| rest.starts_with('/')))
}

pub(crate) fn is_test(path: &Path) -> bool {
    path.to_string_lossy().ends_with(".test.ts")
}

pub fn paths() -> Vec<&'static str> {
    base::files().keys().copied().chain(place::linked_files().iter().copied()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_s_folder_replaces_the_home_one_and_is_set_once() {
        let chosen = tempfile::tempdir().expect("folder");
        assert_eq!(use_folder(chosen.path().to_path_buf()), Ok(()));
        assert_eq!(folder().as_deref(), Some(chosen.path()));
        assert!(use_folder("/elsewhere".into()).is_err());
    }

    #[test]
    fn a_user_file_wins_over_the_built_in_one_and_is_read_each_time() {
        let folder = tempfile::tempdir().expect("folder");
        let path = paths().into_iter().find(|path| path.ends_with(".md")).expect("a text");
        let built_in = text_in(None, path);
        assert!(!built_in.is_empty());
        assert_eq!(text_in(Some(folder.path()), path), built_in, "nothing overridden yet");
        let mine = override_path(folder.path(), path).expect("plain");
        std::fs::create_dir_all(mine.parent().expect("parent")).expect("dir");
        std::fs::write(&mine, "Mine, from {{NAME}}.\n").expect("edit");
        assert_eq!(text_in(Some(folder.path()), path), format!("Mine, from {}.", brand::NAME));
        std::fs::write(&mine, "Changed again.").expect("edit");
        assert_eq!(text_in(Some(folder.path()), path), "Changed again.", "read each time");
    }

    #[test]
    fn a_disabled_component_is_left_out_of_the_build() {
        for item in embedded::DISABLED {
            let inside = format!("{item}/index.ts");
            assert!(disabled(&inside));
            assert!(!disabled(item), "only what is inside the folder");
            assert!(paths().iter().all(|path| !disabled(path)), "{item} was bundled");
            assert!(listed(&format!("{item}/")).is_empty(), "{item} is still listed");
            assert!(shipped(&inside).is_none(), "{item} is still read");
        }
        assert!(!disabled("providers/any/index.ts"));
    }

    #[test]
    fn the_notes_of_each_layer_join_a_text_where_it_asks_for_them_or_at_its_end() {
        let base = tempfile::tempdir().expect("folder");
        let layers = ["first", "second"].map(|name| base.path().join(name));
        for layer in &layers {
            std::fs::create_dir_all(layer.join("prompt-notes")).expect("dir");
            let name = layer.file_name().unwrap_or_default().to_string_lossy().into_owned();
            std::fs::write(layer.join("prompt-notes/zz.md"), format!("From the {name}.\n")).expect("write");
        }
        assert_eq!(noted("Rules.", "prompt-notes/zz.md"), "Rules.", "no layer has a note");
        assert_eq!(noted("Rules. {{NOTES}}End.", "prompt-notes/zz.md"), "Rules. End.");
        assert!(use_links(layers.to_vec()).is_ok());
        let joined = "From the second.\n\nFrom the first.";
        assert_eq!(noted("Rules.", "prompt-notes/zz.md"), format!("Rules.\n\n{joined}"));
        assert_eq!(noted("Rules. {{NOTES}} End.", "prompt-notes/zz.md"), format!("Rules. {joined} End."));
    }

    #[test]
    fn the_tests_beside_a_plugin_are_not_content() {
        let folder = tempfile::tempdir().expect("folder");
        for path in ["things/a/index.ts", "things/a/a.test.ts"] {
            let file = override_path(folder.path(), path).expect("plain");
            std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
            std::fs::write(file, "export const a = 1;\n").expect("write");
        }
        assert_eq!(listed_in(Some(folder.path()), "things/"), ["things/a/index.ts"]);
        for prefix in ["connectors/", "workflows/"] {
            assert!(listed(prefix).iter().all(|path| !is_test(Path::new(path))));
        }
        assert!(paths().iter().all(|path| !is_test(Path::new(path))));
    }

    #[test]
    fn a_debug_build_reads_the_sdk_and_the_content_from_the_repository() {
        assert_eq!((sdk_installed(), content_installed()), (cfg!(debug_assertions), cfg!(debug_assertions)));
        assert!(paths().iter().all(|path| *path != "package.json"), "only what is inside the folders is content");
        assert!(missing(SDK).contains("sdk install <repository> --path sdk"));
    }

    #[test]
    fn only_plain_paths_are_read_or_written() {
        let folder = tempfile::tempdir().expect("folder");
        assert!(override_path(folder.path(), "../secrets").is_none());
        assert!(override_path(folder.path(), "/etc/passwd").is_none());
    }
}
