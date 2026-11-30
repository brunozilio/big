use std::path::Path;

pub const FOLDER: &str = "ui";

const ENDINGS: [&str; 4] = script::typescript::UI_ENDINGS;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct UiModule {
    pub layer: String,
    pub path: String,
}

fn module_file(name: &str) -> bool {
    !name.starts_with('.') && ENDINGS.iter().any(|ending| name.ends_with(ending) && !name.ends_with(&format!(".d{ending}")))
}

fn modules_of(layer: &content::Layer) -> Vec<UiModule> {
    let Ok(entries) = std::fs::read_dir(layer.root.join(FOLDER)) else { return Vec::new() };
    let mut found: Vec<UiModule> = entries
        .flatten()
        .filter(|entry| entry.path().is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| module_file(name))
        .map(|name| format!("{FOLDER}/{name}"))
        .filter(|path| layer.file(path).is_some())
        .map(|path| UiModule { layer: layer.name.clone(), path })
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

pub fn ui_modules_in(layers: &[content::Layer]) -> Vec<UiModule> {
    layers.iter().flat_map(modules_of).collect()
}

pub fn ui_modules() -> Vec<UiModule> {
    ui_modules_in(content::linked_layers())
}

fn beside(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    parts.len() > 2 && parts[0] == FOLDER && parts.iter().all(|part| !part.is_empty() && *part != "." && *part != "..") && parts.last().is_some_and(|name| module_file(name))
}

pub fn ui_module_in(layers: &[content::Layer], layer: &str, path: &str) -> Option<Result<String, String>> {
    let listed = beside(path) || ui_modules_in(layers).into_iter().any(|module| module.layer == layer && module.path == path);
    let found = layers.iter().find(|known| known.name == layer).filter(|_| listed)?;
    let file = found.file(path).filter(|file| file.is_file())?;
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) => return Some(Err(format!("{}: {error}", Path::new(path).display()))),
    };
    Some(script::typescript::ui_module(path, &text))
}

pub fn ui_module(layer: &str, path: &str) -> Option<Result<String, String>> {
    ui_module_in(content::linked_layers(), layer, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(root: &Path) -> content::Layer {
        content::Layer { name: "flow".into(), root: root.to_path_buf(), ignore: vec!["ui/hidden.tsx".into()], base: false }
    }

    #[test]
    fn a_linked_layer_lists_its_page_modules_and_serves_each_compiled() {
        let base = tempfile::tempdir().expect("folder");
        std::fs::create_dir_all(base.path().join("ui/nested")).expect("dir");
        let module = "export default function plugin(host: any) { const { React } = host; host.block(\"x\", () => <i />); }\n";
        for name in ["board.tsx", "hidden.tsx", "types.d.ts", "notes.md", "nested/deep.tsx"] {
            std::fs::write(base.path().join("ui").join(name), module).expect("write");
        }
        let layers = [layer(base.path())];
        let listed = ui_modules_in(&layers);
        assert_eq!(listed, vec![UiModule { layer: "flow".into(), path: "ui/board.tsx".into() }]);
        let code = ui_module_in(&layers, "flow", "ui/board.tsx").expect("listed").expect("compiled");
        assert!(code.contains("React.createElement"), "{code}");
        assert!(ui_module_in(&layers, "flow", "ui/hidden.tsx").is_none(), "an ignored module is not served");
        let helper = ui_module_in(&layers, "flow", "ui/nested/deep.tsx").expect("served beside the modules").expect("compiled");
        assert!(helper.contains("React.createElement"), "{helper}");
        assert!(ui_module_in(&layers, "flow", "ui/nested/missing.tsx").is_none());
        assert!(ui_module_in(&layers, "flow", "ui/nested/../../secret.tsx").is_none());
        assert!(ui_module_in(&layers, "flow", "ui/nested/notes.md").is_none());
        assert!(ui_module_in(&layers, "flow", "../secret.tsx").is_none());
        assert!(ui_module_in(&layers, "other", "ui/board.tsx").is_none());
    }
}
