use std::collections::BTreeMap;

use regex::{Regex, RegexSet};
use serde::Deserialize;
use serde_json::Value;

use super::invoked::{Wrappers, invocations, peeled_program};
use super::repeats::Repeats;

pub const FILE: &str = "shell/output.ts";
pub const EXPORT: &str = "output";

const SCHEMA_VERSION: u64 = 1;
const WORTH_FILTERING: usize = 400;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    #[serde(default)]
    schema_version: Option<u64>,
    #[serde(default)]
    plain_env: BTreeMap<String, String>,
    #[serde(default)]
    wrappers: Vec<String>,
    #[serde(default)]
    filters: Vec<Declared>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declared {
    name: String,
    commands: Vec<String>,
    #[serde(default)]
    hides: String,
    #[serde(default)]
    noise: Vec<String>,
    #[serde(default)]
    repeats: Option<DeclaredRepeats>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclaredRepeats {
    what: String,
    heading: String,
    place: String,
}

#[derive(Debug)]
struct Filter {
    name: String,
    commands: Vec<Vec<String>>,
    hides: Vec<String>,
    noise: RegexSet,
    repeats: Option<Repeats>,
}

#[derive(Debug, Default)]
pub struct Rules {
    env: BTreeMap<String, String>,
    wrappers: Wrappers,
    filters: Vec<Filter>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filtered {
    pub text: String,
    pub hidden: usize,
    pub by: Vec<String>,
    pub hides: Vec<String>,
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

fn compiled(declared: Declared) -> Result<Filter, String> {
    let said = |error: regex::Error| format!("the filter {}: {error}", declared.name);
    let repeats = match &declared.repeats {
        None => None,
        Some(repeats) => Some(Repeats {
            what: repeats.what.clone(),
            heading: Regex::new(&repeats.heading).map_err(said)?,
            place: Regex::new(&repeats.place).map_err(said)?,
        }),
    };
    let noise = RegexSet::new(&declared.noise).map_err(said)?;
    let commands: Vec<Vec<String>> = declared.commands.iter().map(|command| words(command)).collect();
    let hides = declared.hides.split(',').map(|what| what.trim().to_owned()).filter(|what| !what.is_empty()).collect();
    Ok(Filter {
        commands: commands.into_iter().filter(|command| !command.is_empty()).collect(),
        hides,
        noise,
        repeats,
        name: declared.name,
    })
}

fn layer(declared: &Value) -> Result<Layer, String> {
    let layer = Layer::deserialize(declared).map_err(|error| error.to_string())?;
    match layer.schema_version {
        Some(version) if version > SCHEMA_VERSION => {
            Err(format!("schema_version {version} is newer than the {SCHEMA_VERSION} this version reads"))
        }
        _ => Ok(layer),
    }
}

impl Rules {
    pub fn read(layers: &[Result<Value, String>]) -> (Self, Vec<String>) {
        let mut rules = Self::default();
        let mut problems = Vec::new();
        for declared in layers {
            let layer = match declared.as_ref().map_err(String::clone).and_then(layer) {
                Ok(layer) => layer,
                Err(error) => {
                    problems.push(format!("{FILE} does not load: {error}"));
                    continue;
                }
            };
            for (name, value) in layer.plain_env {
                rules.env.entry(name).or_insert(value);
            }
            rules.wrappers.extend(layer.wrappers.iter().map(|wrapper| words(wrapper)));
            for declared in layer.filters {
                if rules.filters.iter().any(|filter| filter.name == declared.name) {
                    continue;
                }
                match compiled(declared) {
                    Ok(filter) => rules.filters.push(filter),
                    Err(error) => problems.push(format!("{FILE}: {error}")),
                }
            }
        }
        (rules, problems)
    }

    pub fn plain_env(&self) -> impl Iterator<Item = (&str, &str)> {
        self.env.iter().map(|(name, value)| (name.as_str(), value.as_str()))
    }

    pub fn program(&self, command: &str) -> String {
        peeled_program(command, &self.wrappers)
    }

    pub fn filter(&self, command: &str, output: &str) -> Option<Filtered> {
        let invocations = invocations(command, &self.wrappers)?;
        let chosen: Vec<&Filter> =
            self.filters.iter().filter(|filter| invocations.iter().any(|words| filter.applies(words))).collect();
        if chosen.is_empty() {
            return None;
        }
        let noise = |line: &&str| chosen.iter().any(|filter| filter.noise.is_match(line.trim()));
        let kept: Vec<&str> = output.lines().filter(|line| !noise(line)).collect();
        let mut hidden = output.lines().count() - kept.len();
        let mut text = kept.join("\n");
        for repeats in chosen.iter().filter_map(|filter| filter.repeats.as_ref()) {
            let before = text.lines().count();
            text = repeats.grouped(&text);
            hidden += before.saturating_sub(text.lines().count());
        }
        let mut hides: Vec<String> = Vec::new();
        for what in chosen.iter().flat_map(|filter| &filter.hides) {
            if !hides.contains(what) {
                hides.push(what.clone());
            }
        }
        (output.len().saturating_sub(text.len()) >= WORTH_FILTERING).then(|| Filtered {
            text,
            hidden,
            by: chosen.iter().map(|filter| filter.name.clone()).collect(),
            hides,
        })
    }
}

impl Filter {
    fn applies(&self, words: &[String]) -> bool {
        self.commands.iter().any(|command| words.starts_with(command))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINKED: &str = r#"{
        "wrappers": ["run through", "via"],
        "plain_env": { "TOOL_COLOR": "never", "NO_COLOR": "2" },
        "filters": [
            { "name": "maker", "commands": ["maker"], "hides": "steps, repeats", "noise": ["^step \\d+$"],
              "repeats": { "what": "warning", "heading": "^warning: ", "place": "^\\s*at (.*)$" } },
            { "name": "prover", "commands": ["prover all"], "hides": "proofs, steps", "noise": ["^proved "] }
        ]
    }"#;
    const PLATFORM: &str = r#"{ "schema_version": 1, "plain_env": { "NO_COLOR": "1" }, "filters": [{ "name": "maker", "commands": ["other"] }] }"#;

    fn declared(text: &str) -> Result<Value, String> {
        serde_json::from_str(text).map_err(|error| error.to_string())
    }

    fn rules() -> Rules {
        let (rules, problems) = Rules::read(&[declared(LINKED), declared(PLATFORM)]);
        assert!(problems.is_empty(), "{problems:?}");
        rules
    }

    fn steps(count: usize) -> String {
        (0..count).map(|at| format!("  step {at}\n")).collect()
    }

    #[test]
    fn noise_is_hidden_and_the_rest_kept() {
        let output = format!("{}broken\n\nfailures:\n  at a", steps(60));
        let filtered = rules().filter("X=1 via --fast maker go", &output).expect("filtered");
        assert_eq!(filtered.text, "broken\n\nfailures:\n  at a");
        assert_eq!((filtered.hidden, filtered.by), (60, vec!["maker".to_owned()]));
        assert_eq!(filtered.hides, ["steps", "repeats"]);
    }

    #[test]
    fn a_small_saving_an_unknown_command_or_a_pipe_leaves_the_output_alone() {
        assert_eq!(rules().filter("maker", &steps(3)), None);
        assert_eq!(rules().filter("ls -la", &steps(90)), None);
        assert_eq!(rules().filter("maker | tail", &steps(90)), None);
        assert_eq!(rules().filter("prover some", &steps(90)), None, "the declared words all have to lead");
        assert_eq!(Rules::default().filter("maker", &steps(90)), None);
    }

    #[test]
    fn every_part_of_a_chained_command_brings_its_filter() {
        let output = format!("{}proved a\nproved b\nend", steps(60));
        let filtered = rules().filter("maker && prover all -v", &output).expect("filtered");
        assert_eq!(filtered.text, "end");
        assert_eq!(filtered.by, ["maker", "prover"]);
        assert_eq!(filtered.hides, ["steps", "repeats", "proofs"]);
    }

    #[test]
    fn a_repeated_block_is_shown_once_and_counted_as_hidden() {
        let block = |at: usize| format!("warning: unused `v{at}`\n at f{at}:1\n  |\n  | {}", "x".repeat(60));
        let output = (0..8).map(block).collect::<Vec<_>>().join("\n\n");
        let filtered = rules().filter("maker", &output).expect("filtered");
        assert!(filtered.text.ends_with("… [7 more of this warning: f1:1, f2:1, f3:1, f4:1, f5:1, f6:1, f7:1]"));
        assert_eq!(filtered.hidden, output.lines().count() - filtered.text.lines().count());
        assert_eq!(rules().filter("prover all", &output), None);
    }

    #[test]
    fn layers_add_up_and_the_first_one_names_a_filter_or_a_variable() {
        let rules = rules();
        assert_eq!(rules.plain_env().collect::<Vec<_>>(), [("NO_COLOR", "2"), ("TOOL_COLOR", "never")]);
        assert_eq!(rules.program("run through maker x"), "maker");
        assert_eq!(rules.filter("other", &steps(90)), None);
    }

    #[test]
    fn a_broken_newer_or_wrong_pattern_is_left_out_and_named() {
        let bad = r#"{ "filters": [{ "name": "a", "commands": ["a"], "noise": ["("] }, { "name": "b", "commands": ["b"], "noise": ["^n"] }] }"#;
        let layers = [declared("nope"), declared(r#"{ "schema_version": 9 }"#), declared(bad)];
        let (rules, problems) = Rules::read(&layers);
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(rules.filter("b", &"n123\n".repeat(90)).is_some(), "the good filter of that layer stays");
    }
}
