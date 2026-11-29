use std::path::Path;

use crate::resources::{Resources, script_candidates};

pub const ENTRY: &str = "@entry";

const SDK: &str = "sdk";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub modules: Vec<(String, String)>,
}

struct Layers<'a>(&'a Resources);

impl content::Source for Layers<'_> {
    fn text(&self, path: &str) -> Option<String> {
        self.0.find(path).map(|found| found.text)
    }

    fn base(&self, from: &str, spec: &str) -> Result<String, String> {
        if spec.starts_with("./") || spec.starts_with("../") {
            let folder = Path::new(from).parent().unwrap_or(Path::new(""));
            content::normalized(&folder.join(spec))
                .ok_or_else(|| format!("the import {spec} leaves the resource folders"))
        } else if spec == SDK || spec.starts_with("sdk/") {
            Ok(spec.to_owned())
        } else {
            Err(format!("the import {spec} is not the sdk nor a relative path"))
        }
    }

    fn candidates(&self, base: &str) -> Vec<String> {
        if base == SDK { script_candidates("sdk/index") } else { script_candidates(base) }
    }
}

pub fn bundle(resources: &Resources, root: &str) -> Result<Bundle, String> {
    let layers = Layers(resources);
    let mut walk = content::Walk::new(&layers);
    let sdk = walk.resolve(SDK, SDK, &[])?;
    walk.visit(&sdk)?;
    walk.visit(root)?;
    let mut modules = walk.modules();
    let quoted = |text: &str| serde_json::to_string(text).unwrap_or_default();
    modules.push((ENTRY.to_owned(), format!("import {};\nexport {{ host }} from {};\n", quoted(root), quoted(&sdk))));
    Ok(Bundle { modules })
}
