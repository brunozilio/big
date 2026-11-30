use std::sync::{Arc, Mutex, PoisonError};

use domain::output::Rules;
use serde_json::Value;

const FILE: &str = content::declarations::SHELL_OUTPUT;
const EXPORT: &str = "output";

type Read = (Vec<Result<Value, String>>, Arc<Rules>);

static READ: Mutex<Option<Read>> = Mutex::new(None);

pub fn rules() -> Arc<Rules> {
    let layers = content::layer_results(FILE, EXPORT);
    let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((known, rules)) = read.as_ref()
        && *known == layers
    {
        return Arc::clone(rules);
    }
    let (rules, problems) = Rules::read(&layers);
    for problem in problems {
        tracing::warn!(file = FILE, %problem, "a part of the command output rules is left out");
    }
    let rules = Arc::new(rules);
    *read = Some((layers, Arc::clone(&rules)));
    rules
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_rules_read_whole_and_know_git_s_noise() {
        let shipped = content::value_in(None, FILE, EXPORT).expect("shipped");
        let (rules, problems) = Rules::read(&[Ok(shipped)]);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(rules.plain_env().collect::<Vec<_>>(), [("CLICOLOR", "0"), ("NO_COLOR", "1")]);
        let noise = [
            "  (use \"git restore <file>...\" to discard changes in working directory)",
            "remote: Counting objects: 100% (5/5), done.",
            "Writing objects: 100% (3/3), 300 bytes | 300.00 KiB/s, done.",
            "Total 3 (delta 2), reused 0 (delta 0), pack-reused 0",
        ];
        let state = ["modified:   src/a.rs", "Changes not staged for commit:", "Total cost: 3", "To host.test:o/r.git"];
        let output = [noise.repeat(5), state.to_vec()].concat().join("\n");
        let filtered = rules.filter("git push", &output).expect("filtered");
        assert_eq!(filtered.text, state.join("\n"));
        assert_eq!((filtered.hidden, filtered.by), (20, vec!["git".to_owned()]));
        assert_eq!(filtered.hides, ["hints", "progress"]);
    }

    #[test]
    fn each_layer_adds_its_rules_and_a_broken_one_is_left_out() {
        let base = tempfile::tempdir().expect("base");
        let layers = ["broken", "empty", "good"].map(|name| base.path().join(name));
        let sources = [
            "throw new Error('no');",
            "export const other = {};",
            "import type { ShellOutput } from \"sdk/shell.ts\";\nexport const output: ShellOutput = { plain_env: { MAKER_COLOR: \"0\" } };",
        ];
        for (layer, source) in layers.iter().zip(sources) {
            let file = layer.join(FILE);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
            std::fs::write(file, source).expect("write");
        }
        assert!(content::use_links(layers.to_vec()).is_ok());
        let read = content::layer_results(FILE, EXPORT);
        assert_eq!(read.iter().filter(|layer| layer.is_err()).count(), 2, "{read:?}");
        let rules = rules();
        assert_eq!(rules.plain_env().collect::<Vec<_>>(), [("CLICOLOR", "0"), ("MAKER_COLOR", "0"), ("NO_COLOR", "1")]);
    }
}
