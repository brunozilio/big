use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use script::typescript::compile_named;

use crate::resources::{Resources, script_candidates};

pub const ENTRY: &str = "@entry";

const SDK: &str = "sdk";

const MOVED: &str = "@moved/";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub modules: Vec<(String, String)>,
}

pub fn bundle(resources: &Resources, root: &str) -> Result<Bundle, String> {
    let sdk = resolve(resources, None, SDK, &[])?;
    let mut seen = BTreeSet::new();
    let mut modules = Vec::new();
    visit(resources, &sdk, &mut seen, &mut modules)?;
    visit(resources, root, &mut seen, &mut modules)?;
    let quoted = |text: &str| serde_json::to_string(text).unwrap_or_default();
    modules.push((ENTRY.to_owned(), format!("import {};\nexport {{ host }} from {};\n", quoted(root), quoted(&sdk))));
    Ok(Bundle { modules })
}

fn visit(
    resources: &Resources,
    id: &str,
    seen: &mut BTreeSet<String>,
    modules: &mut Vec<(String, String)>,
) -> Result<(), String> {
    if !seen.insert(id.to_owned()) {
        return Ok(());
    }
    if let Some((found, names)) = id.strip_prefix(MOVED).and_then(|rest| rest.split_once('?')) {
        return shim(resources, id, found, names, seen, modules);
    }
    let found = resources.find(id).ok_or_else(|| format!("the module {id} was not found"))?;
    let (code, imports) = compile_named(id, &found.text, |spec, names| resolve(resources, Some(id), spec, names))?;
    for import in imports {
        visit(resources, &import, seen, modules)?;
    }
    modules.push((id.to_owned(), code));
    Ok(())
}

fn resolve(resources: &Resources, from: Option<&str>, spec: &str, names: &[String]) -> Result<String, String> {
    let base = if spec.starts_with("./") || spec.starts_with("../") {
        let folder = from.and_then(|from| Path::new(from).parent()).unwrap_or(Path::new(""));
        normalized(&folder.join(spec)).ok_or_else(|| format!("the import {spec} leaves the resource folders"))?
    } else if spec == SDK || spec.starts_with("sdk/") {
        spec.to_owned()
    } else {
        return Err(format!("the import {spec} is not the sdk nor a relative path"));
    };
    let candidates = if base == SDK { script_candidates("sdk/index") } else { script_candidates(&base) };
    let importer = from.unwrap_or(spec);
    let found = content::retired::resolve(
        &content::retired::table(),
        &candidates,
        &|candidate| resources.find(candidate).is_some(),
        importer,
    )
    .ok_or_else(|| format!("the import {spec} was not found"))?;
    let table = content::moved::table();
    let mut taken = content::moved::warned(&table, &found, names, importer);
    let moved = content::moved::entry(&table, &found).filter(|entry| resources.find(&entry.to).is_some());
    match moved {
        Some(_) if !taken.is_empty() => {
            if names.iter().any(|name| name == "default") {
                taken.push("default".to_owned());
            }
            Ok(format!("{MOVED}{found}?{}", taken.join(",")))
        }
        _ => Ok(found),
    }
}

fn shim(
    resources: &Resources,
    id: &str,
    found: &str,
    names: &str,
    seen: &mut BTreeSet<String>,
    modules: &mut Vec<(String, String)>,
) -> Result<(), String> {
    let table = content::moved::table();
    let entry = content::moved::entry(&table, found).ok_or_else(|| format!("the module {id} was not found"))?;
    visit(resources, found, seen, modules)?;
    visit(resources, &entry.to, seen, modules)?;
    let quoted = |text: &str| serde_json::to_string(text).unwrap_or_default();
    let (kept, moved): (Vec<&str>, Vec<&str>) = names.split(',').partition(|name| *name == "default");
    let mut code =
        format!("export * from {};\nexport {{ {} }} from {};\n", quoted(found), moved.join(", "), quoted(&entry.to));
    if !kept.is_empty() {
        code.push_str(&format!("export {{ default }} from {};\n", quoted(found)));
    }
    modules.push((id.to_owned(), code));
    Ok(())
}

fn normalized(path: &Path) -> Option<String> {
    let mut parts = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part),
            Component::ParentDir => {
                if !parts.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.to_string_lossy().replace('\\', "/"))
}
