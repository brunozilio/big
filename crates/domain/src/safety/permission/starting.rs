use serde::Deserialize;

use super::Grant;

pub const FILE: &str = "safety/allowed-commands.json";

const SCHEMA_VERSION: u64 = 1;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Starting {
    commands: Vec<String>,
    runners: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    #[serde(default)]
    schema_version: Option<u64>,
    #[serde(default)]
    commands: Vec<String>,
    #[serde(default)]
    runners: Vec<String>,
}

fn joined(into: &mut Vec<String>, listed: Vec<String>) {
    for entry in listed {
        let entry = entry.split_whitespace().collect::<Vec<_>>().join(" ");
        if !entry.is_empty() && !into.contains(&entry) {
            into.push(entry);
        }
    }
}

fn layer(text: &str) -> Result<Layer, String> {
    let layer: Layer = serde_json::from_str(text).map_err(|error| error.to_string())?;
    match layer.schema_version {
        Some(version) if version > SCHEMA_VERSION => {
            Err(format!("schema_version {version} is newer than the {SCHEMA_VERSION} this version reads"))
        }
        _ => Ok(layer),
    }
}

impl Starting {
    pub fn read(layers: &[String]) -> (Self, Vec<String>) {
        let mut starting = Self::default();
        let mut problems = Vec::new();
        for text in layers {
            match layer(text) {
                Ok(Layer { commands, runners, .. }) => {
                    joined(&mut starting.commands, commands);
                    joined(&mut starting.runners, runners);
                }
                Err(error) => problems.push(format!("{FILE} does not load: {error}")),
            }
        }
        (starting, problems)
    }

    pub fn commands(&self) -> &[String] {
        &self.commands
    }

    pub fn runners(&self) -> &[String] {
        &self.runners
    }

    pub fn grants(&self) -> Vec<Grant> {
        self.commands.iter().map(|command| Grant::Command(command.clone())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_layer_adds_its_commands_and_runners_once() {
        let platform = r#"{ "schema_version": 1, "commands": ["ls", "tool  status"], "runners": ["tool"] }"#;
        let linked = r#"{ "commands": ["tool status", "other run"], "runners": ["other", "tool"] }"#;
        let (starting, problems) = Starting::read(&[platform.into(), linked.into()]);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(starting.commands(), ["ls", "tool status", "other run"]);
        assert_eq!(starting.runners(), ["tool", "other"]);
        assert_eq!(starting.grants()[2], Grant::Command("other run".into()));
    }

    #[test]
    fn a_broken_or_newer_layer_is_left_out_and_named() {
        let good = r#"{ "commands": ["ls"] }"#;
        let layers = [good.into(), "nope".into(), r#"{ "schema_version": 9 }"#.into(), r#"{ "extra": 1 }"#.into()];
        let (starting, problems) = Starting::read(&layers);
        assert_eq!(starting.commands(), ["ls"]);
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems[1].contains("newer"), "{problems:?}");
    }
}
