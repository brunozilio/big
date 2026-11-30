use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Ran {
    pub findings: Vec<String>,
    pub ids: BTreeMap<String, BTreeSet<String>>,
}

pub fn parsed(text: &str) -> Ran {
    let mut ran = Ran::default();
    for line in text.lines() {
        match line.split_once('\t') {
            Some(("finding", finding)) => ran.findings.push(finding.to_owned()),
            Some(("plugin", folder)) => {
                ran.ids.entry(folder.to_owned()).or_default();
            }
            Some(("id", rest)) => {
                if let Some((folder, id)) = rest.split_once('\t') {
                    ran.ids.entry(folder.to_owned()).or_default().insert(id.to_owned());
                }
            }
            _ => {}
        }
    }
    ran
}

pub fn ran(root: &Path) -> Result<Ran, Box<dyn std::error::Error>> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = std::process::Command::new(cargo)
        .current_dir(root)
        .args(["run", "--quiet", "-p", "connectors", "--bin", "conformance", "--"])
        .arg(root.join("content"))
        .output()?;
    if !output.status.success() {
        return Err(format!("the conformance harness did not run: {}", String::from_utf8_lossy(&output.stderr)).into());
    }
    Ok(parsed(&String::from_utf8_lossy(&output.stdout)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_harness_output_reads_as_findings_and_ids() {
        let ran =
            parsed("finding\tconformance connectors/x: a.b has no case\nplugin\tx\nid\tx\tconnector:x\nid\tx\taction:x/a.b\nplugin\ty\nnoise\n");
        assert_eq!(ran.findings, ["conformance connectors/x: a.b has no case"]);
        let of = |folder: &str| ran.ids.get(folder).map(|ids| ids.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(of("x"), Some(vec!["action:x/a.b", "connector:x"]));
        assert_eq!((of("y"), of("z")), (Some(Vec::new()), None));
    }
}
