use std::sync::{Arc, Mutex, PoisonError};

use domain::output::{FILE, Rules};

type Read = (Vec<String>, Arc<Rules>);

static READ: Mutex<Option<Read>> = Mutex::new(None);

pub fn rules() -> Arc<Rules> {
    let layers = content::layers(FILE);
    let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((known, rules)) = read.as_ref()
        && *known == layers
    {
        return Arc::clone(rules);
    }
    let (rules, problems) = Rules::read(&layers);
    for problem in problems {
        tracing::warn!(%problem, "a part of the command output rules is left out");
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
        let shipped = content::builtin_text(FILE).expect("shipped");
        let (rules, problems) = Rules::read(&[shipped]);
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
}
