use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::{Value, json};

use crate::hooks::BUILTIN_SCRIPT;
use crate::tools::script_tool::{Capabilities, Declaration};

const READ: &str = "@read";

const MOST_READING: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub(crate) struct Loaded {
    pub entry: String,
    pub modules: Vec<(String, String)>,
}

struct Refused;

impl script::Host for Refused {
    fn call(&self, function: &str, _: Value) -> Result<Value, String> {
        Err(format!("{function} is not offered while a script is read"))
    }
}

pub(crate) fn loaded(file: &str) -> Result<Loaded, String> {
    if let Some(scoped) = content::scoped_modules(file) {
        let (entry, modules) = scoped?;
        return Ok(Loaded { entry, modules });
    }
    let file = content::unscoped(file);
    let entry = match file.strip_prefix(BUILTIN_SCRIPT) {
        Some(path) => path.to_owned(),
        None => std::path::absolute(file).map_err(|error| format!("{file}: {error}"))?.display().to_string(),
    };
    let (entry, modules) = content::modules_at(content::folder().as_deref(), &entry)?;
    Ok(Loaded { entry, modules })
}

pub(crate) fn given(file: &str, text: &str) -> Result<Loaded, String> {
    let entry = file.strip_prefix(BUILTIN_SCRIPT).unwrap_or(file);
    let (entry, modules) = content::modules_with(content::folder().as_deref(), entry, text)?;
    Ok(Loaded { entry, modules })
}

fn reader(entry: &str, names: &[&str]) -> String {
    format!(
        r#"import * as read from {entry};
const NAMES = {names};
const shown = (value) => (value === undefined || typeof value === "function" ? null : value);
export const shape = {{
  default: read.default !== undefined,
  ...Object.fromEntries(NAMES.map((name) => [name, shown(read[name])])),
}};
"#,
        entry = json!(entry),
        names = json!(names),
    )
}

impl Loaded {
    pub(crate) fn exported(&self, names: &[&str]) -> Result<Value, String> {
        let mut modules = self.modules.clone();
        modules.push((READ.to_owned(), reader(&self.entry, names)));
        let stop = Arc::new(AtomicBool::new(false));
        let limit = script::Limit::Busy(MOST_READING);
        script::run_modules(&modules, READ, "shape", &[], Arc::new(Refused), stop, limit)
    }

    pub(crate) fn value(&self, export: &str) -> Result<Value, String> {
        script::exported_in(&self.modules, &self.entry, export)
    }

    pub(crate) fn outline(&self, export: &str) -> Result<Value, String> {
        script::outline_in(&self.modules, &self.entry, export)
    }

    pub(crate) fn exports(&self, export: &str) -> bool {
        script::exports_in(&self.modules, &self.entry, export)
    }

    pub(crate) fn empty(&self, export: &str) -> bool {
        script::empty_function_in(&self.modules, &self.entry, export)
    }

    pub(crate) fn capabilities(&self, shown: &str) -> Result<Capabilities, String> {
        let read = self.exported(&["capabilities"]).map_err(|error| format!("{shown}: {error}"))?;
        Capabilities::listed(Some(&read["capabilities"]), Declaration::Export)
            .map_err(|error| format!("{shown}: {error}"))
    }

    pub(crate) fn run(
        &self,
        call: Call<'_>,
        host: Arc<dyn script::Host>,
        stop: Arc<AtomicBool>,
    ) -> Result<Value, String> {
        let Call { export, arguments, data, limit } = call;
        script::run_modules_in(&self.modules, &self.entry, export, arguments, data, host, stop, limit)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Call<'a> {
    pub export: &'a str,
    pub arguments: &'a [Value],
    pub data: &'a Value,
    pub limit: script::Limit,
}

#[cfg(test)]
#[path = "script_modules_tests.rs"]
mod tests;
