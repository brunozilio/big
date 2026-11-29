use crate::resources::Resources;

pub use content::workflow_run::ENTRY;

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

impl content::Source for Layers<'_> {
    fn text(&self, path: &str) -> Option<String> {
        self.0.find(path).map(|found| found.text)
    }

    fn base(&self, from: &str, spec: &str) -> Result<String, String> {
        content::layer_base(from, spec)
    }

    fn candidates(&self, base: &str) -> Vec<String> {
        content::layer_candidates(base)
    }

    fn tables(&self) -> Vec<String> {
        content::layer_tables(self.0.layer_dirs().map(|(_, dir)| dir))
    }
}

pub fn bundle(resources: &Resources, root: &str) -> Result<Bundle, String> {
    let layers = Layers(resources);
    let modules = content::workflow_run::bundled(&layers, &layers.scope(), root)?;
    Ok(Bundle { modules })
}
