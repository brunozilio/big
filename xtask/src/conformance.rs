use std::collections::BTreeMap;
use std::path::Path;

use crate::published::{Core, Plugins};

fn published(root: &Path, plugins: Plugins) -> Result<(Core, Plugins), Box<dyn std::error::Error>> {
    Ok((crate::routes::routes(root)?, plugins))
}

pub fn findings(root: &Path) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let ran = crate::harness::ran(root)?;
    let (core, plugins) = published(root, ran.ids)?;
    let mut found = ran.findings;
    found.extend(crate::published::findings(root, &core, &plugins)?);
    Ok(found)
}

pub fn run(root: &Path, publish: bool) -> Result<(), Box<dyn std::error::Error>> {
    if publish {
        let (core, plugins) = published(root, crate::harness::ran(root)?.ids)?;
        let added: BTreeMap<String, usize> = crate::published::publish(root, &core, &plugins)?;
        for (ledger, added) in added {
            println!("conformance: {added} new published id(s) in {ledger}");
        }
    }
    let found = findings(root)?;
    for finding in &found {
        eprintln!("{finding}");
    }
    if found.is_empty() {
        println!("conformance: ok");
        Ok(())
    } else {
        Err(format!("{} conformance finding(s)", found.len()).into())
    }
}
