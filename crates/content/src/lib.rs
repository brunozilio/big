use std::path::{Path, PathBuf};

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/content.rs"));
}

#[cfg(test)]
mod bridge_tests;
#[cfg(test)]
mod bundle;
pub mod config;
pub mod declarations;
mod edit;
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
#[cfg(test)]
mod sdk_tests;
#[cfg(test)]
mod steps_tests;
pub mod workflow_run;
#[cfg(test)]
mod workflow_run_conformance;

pub use edit::{Origin, editable, editing_root, origin, restore, write};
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
pub use place::{
    Layer, Mode, folder, home, installs, is_linked, linked_files, linked_layers, linked_roots, links, live_root, mode, relink, repository_root, shipped, skills, use_folder, use_links,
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

pub fn builtin(path: &str) -> Option<&'static [u8]> {
    embedded::FILES.iter().find(|(file, _)| *file == path).map(|(_, bytes)| *bytes)
}

pub fn shipped_files() -> Vec<(&'static str, &'static [u8])> {
    embedded::FILES.iter().map(|(file, bytes)| (*file, *bytes)).collect()
}

pub fn builtin_files(prefix: &str) -> Vec<(&'static str, std::borrow::Cow<'static, [u8]>)> {
    let embedded = embedded::FILES
        .iter()
        .filter(|(file, _)| file.starts_with(prefix))
        .map(|(file, bytes)| (*file, shipped(file).unwrap_or(std::borrow::Cow::Borrowed(*bytes))));
    let linked = place::linked_files()
        .iter()
        .filter(|file| file.starts_with(prefix))
        .filter_map(|file| shipped(file).map(|bytes| (*file, bytes)));
    let repository = place::repository_files()
        .iter()
        .filter(|file| file.starts_with(prefix) && !place::linked_files().contains(file))
        .filter_map(|file| shipped(file).map(|bytes| (*file, bytes)));
    embedded.chain(linked).chain(repository).collect()
}

pub fn sdk_files() -> Vec<(&'static str, std::borrow::Cow<'static, [u8]>)> {
    builtin_files(&format!("{SDK}/"))
}

pub fn sdk_installed() -> bool {
    !sdk_files().is_empty()
}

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
    let repository = place::repository_files().iter().filter(|file| !place::linked_files().contains(file));
    let shipped = embedded::FILES.iter().map(|(file, _)| *file);
    shipped.chain(place::linked_files().iter().copied()).chain(repository.copied()).collect()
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
    fn the_sdk_is_not_built_into_the_binary_and_a_debug_build_reads_it_from_the_repository() {
        assert!(embedded::FILES.iter().all(|(path, _)| !path.starts_with("sdk/")));
        assert!(builtin("sdk/index.js").is_none());
        assert_eq!(sdk_installed(), cfg!(debug_assertions));
        assert_eq!(shipped("sdk/index.js").is_some(), cfg!(debug_assertions));
        assert!(shipped("package.json").is_none(), "only the sdk folder is read from there");
    }

    #[test]
    fn only_plain_paths_are_read_or_written() {
        let folder = tempfile::tempdir().expect("folder");
        assert!(override_path(folder.path(), "../secrets").is_none());
        assert!(override_path(folder.path(), "/etc/passwd").is_none());
    }
}
