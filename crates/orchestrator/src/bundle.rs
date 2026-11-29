use std::path::Path;

use crate::resources::{Resources, script_candidates};

pub use content::workflow_run::ENTRY;

const SDK: &str = "sdk";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub modules: Vec<(String, String)>,
}

pub(crate) struct Layers<'a>(pub(crate) &'a Resources);

impl Layers<'_> {
    pub(crate) fn scope(&self) -> Vec<String> {
        self.0.layer_dirs().map(|(_, dir)| dir.display().to_string()).collect()
    }

    pub(crate) fn modules(&self, entries: &[&str]) -> Result<Vec<(String, String)>, String> {
        content::modules_from(self, &self.scope(), entries)
    }
}

pub(crate) struct Owned(pub(crate) Resources);

impl content::Source for Owned {
    fn text(&self, path: &str) -> Option<String> {
        Layers(&self.0).text(path)
    }

    fn base(&self, from: &str, spec: &str) -> Result<String, String> {
        Layers(&self.0).base(from, spec)
    }

    fn candidates(&self, base: &str) -> Vec<String> {
        Layers(&self.0).candidates(base)
    }

    fn tables(&self) -> Vec<String> {
        Layers(&self.0).tables()
    }
}

impl content::Source for Layers<'_> {
    fn text(&self, path: &str) -> Option<String> {
        self.0.find(path).map(|found| found.text)
    }

    fn base(&self, from: &str, spec: &str) -> Result<String, String> {
        if spec.starts_with("./") || spec.starts_with("../") {
            let folder = Path::new(from).parent().unwrap_or(Path::new(""));
            content::normalized(&folder.join(spec))
                .ok_or_else(|| format!("the import {spec} leaves the resource folders"))
        } else if let Some(path) = content::sdk_path(spec) {
            Ok(path)
        } else {
            Err(format!("the import {spec} is not the sdk nor a relative path"))
        }
    }

    fn candidates(&self, base: &str) -> Vec<String> {
        if base == SDK { script_candidates("sdk/index") } else { script_candidates(base) }
    }

    fn tables(&self) -> Vec<String> {
        let layered = self.0.layer_dirs().filter_map(|(_, dir)| content::user_text(Some(dir), content::retired::TABLE));
        layered.chain(content::retired::layers()).collect()
    }
}

pub fn bundle(resources: &Resources, root: &str) -> Result<Bundle, String> {
    let layers = Layers(resources);
    let modules = content::workflow_run::bundled(&layers, &layers.scope(), root)?;
    Ok(Bundle { modules })
}
