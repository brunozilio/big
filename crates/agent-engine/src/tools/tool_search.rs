use std::sync::Mutex;

use crate::model::ToolSpec;

pub use llm_providers::added_tools::{TOOL_SEARCH, loaded_names};

const FOUND: usize = 5;
const MIN_WORD: usize = 3;
const NAME_WEIGHT: usize = 3;

#[derive(Debug, Default)]
pub struct Deferred {
    specs: Vec<ToolSpec>,
    loaded: Mutex<Vec<String>>,
}

impl Deferred {
    pub fn specs(&self) -> &[ToolSpec] {
        &self.specs
    }

    pub fn loaded(&self) -> Vec<ToolSpec> {
        let loaded = self.loaded.lock().map(|loaded| loaded.clone()).unwrap_or_default();
        loaded.iter().filter_map(|name| self.specs.iter().find(|spec| spec.name == *name)).cloned().collect()
    }

    pub fn only(&self, allowed: impl Fn(&str) -> bool) -> Self {
        let specs = self.specs.iter().filter(|spec| allowed(&spec.name)).cloned().collect();
        Self { specs, loaded: Mutex::default() }
    }

    pub fn inherited(&self) -> Self {
        let loaded = self.loaded.lock().map(|loaded| loaded.clone()).unwrap_or_default();
        Self { specs: self.specs.clone(), loaded: Mutex::new(loaded) }
    }

    pub fn announcement(&self) -> String {
        let names: Vec<&str> = self.specs.iter().map(|spec| spec.name.as_str()).collect();
        format!(
            "These tools can be loaded with ToolSearch (query \"select:<name>[,<name>]\") before you call them: {}",
            names.join(", ")
        )
    }

    pub fn waiting(&self) -> Vec<&str> {
        let loaded = self.loaded.lock().map(|loaded| loaded.clone()).unwrap_or_default();
        self.specs
            .iter()
            .map(|spec| spec.name.as_str())
            .filter(|name| !loaded.iter().any(|loaded| loaded == name))
            .collect()
    }

    pub fn is_loaded(&self, name: &str) -> bool {
        self.loaded.lock().is_ok_and(|loaded| loaded.iter().any(|loaded| loaded == name))
    }

    pub fn load(&self, name: &str) -> bool {
        if !self.specs.iter().any(|spec| spec.name == name) {
            return false;
        }
        self.loaded.lock().is_ok_and(|mut loaded| {
            if !loaded.iter().any(|loaded| loaded == name) {
                loaded.push(name.to_owned());
            }
            true
        })
    }

    pub fn search(&self, query: &str) -> Vec<ToolSpec> {
        let found: Vec<&ToolSpec> = match query.strip_prefix("select:") {
            Some(names) => {
                let names: Vec<&str> = names.split(',').map(str::trim).collect();
                self.specs.iter().filter(|spec| names.contains(&spec.name.as_str())).collect()
            }
            None => {
                let words: Vec<String> = query
                    .split_whitespace()
                    .map(str::to_lowercase)
                    .filter(|word| word.chars().count() >= MIN_WORD)
                    .collect();
                let mut scored: Vec<(usize, &ToolSpec)> = self
                    .specs
                    .iter()
                    .map(|spec| {
                        let name = spec.name.to_lowercase();
                        let description = spec.description.to_lowercase();
                        let score = words
                            .iter()
                            .map(|word| {
                                if name.contains(word.as_str()) {
                                    NAME_WEIGHT
                                } else {
                                    usize::from(description.contains(word.as_str()))
                                }
                            })
                            .sum();
                        (score, spec)
                    })
                    .filter(|(score, _)| *score > 0)
                    .collect();
                scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
                scored.into_iter().take(FOUND).map(|(_, spec)| spec).collect()
            }
        };
        if let Ok(mut loaded) = self.loaded.lock() {
            for spec in &found {
                if !loaded.contains(&spec.name) {
                    loaded.push(spec.name.clone());
                }
            }
        }
        found.into_iter().cloned().collect()
    }
}

pub fn defer(specs: Vec<ToolSpec>) -> (Vec<ToolSpec>, Option<Deferred>) {
    defer_declared(specs, &[])
}

pub fn defer_declared(specs: Vec<ToolSpec>, declared: &[String]) -> (Vec<ToolSpec>, Option<Deferred>) {
    let connectors = domain::mcp::served_name(&domain::mcp::connectors_server(), "");
    let own = |name: &str| name.starts_with(concat!("mcp__", brand::command!(), "_")) && !name.starts_with(&connectors);
    let mcp = |spec: &ToolSpec| spec.name.starts_with("mcp__") && !own(&spec.name);
    let many_mcp = specs.iter().filter(|spec| mcp(spec)).count() > crate::limits::mcp_defer_over();
    let deferrable = |spec: &ToolSpec| (many_mcp && mcp(spec)) || declared.contains(&spec.name);
    if !specs.iter().any(deferrable) {
        return (specs, None);
    }
    let (deferred, kept): (Vec<ToolSpec>, Vec<ToolSpec>) = specs.into_iter().partition(deferrable);
    (kept, Some(Deferred { specs: deferred, loaded: Mutex::default() }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn spec(name: &str, description: &str) -> ToolSpec {
        ToolSpec { name: name.into(), description: description.into(), schema: json!({"type": "object"}) }
    }

    #[test]
    fn many_connection_tools_wait_until_searched_for_and_the_app_s_own_do_not() {
        let server = domain::mcp::connectors_server();
        let own = domain::mcp::served_name(&domain::mcp::browser_server(), "navigate");
        let mut specs = vec![spec(&own, "")];
        specs.extend((0..25).map(|n| spec(&domain::mcp::served_name(&server, &format!("t{n}")), "")));
        let (kept, deferred) = defer(specs);
        assert_eq!(kept.into_iter().map(|spec| spec.name).collect::<Vec<_>>(), [own]);
        assert_eq!(deferred.expect("deferred").specs().len(), 25);
    }

    #[test]
    fn loaded_tools_keep_the_order_they_were_loaded_in() {
        let specs = (0..25).map(|n| spec(&format!("mcp__board__tool{n}"), "a Board thing")).collect();
        let deferred = defer(specs).1.expect("deferred");
        for name in ["mcp__board__tool9", "mcp__board__tool3", "mcp__board__tool9"] {
            deferred.search(&format!("select:{name}"));
        }
        let loaded: Vec<String> = deferred.loaded().into_iter().map(|spec| spec.name).collect();
        assert_eq!(loaded, ["mcp__board__tool9", "mcp__board__tool3"]);
    }

    #[test]
    fn loading_more_tools_only_appends_and_a_fork_inherits_what_was_loaded() {
        let specs = (0..25).map(|n| spec(&format!("mcp__board__tool{n}"), "a Board thing")).collect();
        let deferred = defer(specs).1.expect("deferred");
        deferred.search("select:mcp__board__tool7");
        let before: Vec<ToolSpec> = deferred.loaded();
        deferred.search("select:mcp__board__tool1,mcp__board__tool7");
        let after = deferred.loaded();
        assert_eq!(after[..before.len()], before[..], "earlier tools keep their place");
        assert_eq!(after.len(), 2);
        let fork = deferred.inherited();
        assert_eq!(fork.loaded(), after);
        fork.search("select:mcp__board__tool2");
        assert_eq!(deferred.loaded().len(), 2, "the fork's loads stay its own");
    }

    #[test]
    fn many_mcp_tools_wait_until_searched_for() {
        let mut specs = vec![spec("Read", "read a file")];
        specs.extend((0..25).map(|n| spec(&format!("mcp__board__tool{n}"), "a Board thing")));
        specs.push(spec("mcp__board__create_issue", "Create a Board issue"));
        let (kept, deferred) = defer(specs);
        let deferred = deferred.expect("deferred");
        assert_eq!(kept.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Read"]);
        assert!(deferred.announcement().contains("mcp__board__create_issue"));
        assert!(deferred.loaded().is_empty());

        let found = deferred.search("create issue");
        assert_eq!(found.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["mcp__board__create_issue"]);
        assert!(deferred.is_loaded("mcp__board__create_issue"));
        assert_eq!(deferred.search("select:mcp__board__tool3").len(), 1);
        assert_eq!(deferred.loaded().len(), 2);
    }

    #[test]
    fn a_sub_agent_loads_only_what_it_may_use_and_never_its_parent_s() {
        let mut specs = vec![spec("Read", "")];
        specs.extend((0..25).map(|n| spec(&format!("mcp__board__tool{n}"), "")));
        specs.push(spec("mcp__forge__delete_repo", "Delete a repository"));
        let (_, deferred) = defer(specs);
        let parent = deferred.expect("deferred");
        parent.search("select:mcp__forge__delete_repo");
        let child = parent.only(|name| name.starts_with("mcp__board__"));
        assert!(!child.is_loaded("mcp__forge__delete_repo"), "the parent's loads stay the parent's");
        assert!(child.search("select:mcp__forge__delete_repo").is_empty(), "not a tool it may use");
        assert_eq!(child.search("select:mcp__board__tool1").len(), 1);
    }

    fn board() -> Deferred {
        let mut specs: Vec<ToolSpec> = (0..25).map(|n| spec(&format!("mcp__board__tool{n}"), "")).collect();
        specs.extend([
            spec("mcp__board__getBoardIssue", "Get a Board issue by key. Reports how many comments it has."),
            spec("mcp__board__editBoardIssue", "Edit an existing Board issue. Change status with transitionBoardIssue."),
            spec("mcp__board__transitionBoardIssue", "Move a Board issue through its workflow."),
            spec("mcp__board__addCommentToBoardIssue", "Add a comment to a Board issue."),
        ]);
        defer(specs).1.expect("deferred")
    }

    #[test]
    fn short_words_do_not_match_and_a_name_outweighs_a_description() {
        let found = board().search("transition de issue e board");
        assert_eq!(found[0].name, "mcp__board__transitionBoardIssue", "{found:?}");
        assert!(board().search("e de").is_empty(), "words under three letters match nothing");
    }

    #[test]
    fn a_tool_that_declares_itself_deferrable_waits_even_with_few_mcp_tools() {
        let specs = vec![spec("Read", ""), spec("NotebookEdit", "Change a notebook cell"), spec("mcp__a__b", "")];
        let (kept, deferred) = defer_declared(specs, &["NotebookEdit".to_owned()]);
        assert_eq!(kept.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Read", "mcp__a__b"]);
        let deferred = deferred.expect("deferred");
        assert!(deferred.announcement().contains("NotebookEdit"));
        assert_eq!(deferred.search("select:NotebookEdit").len(), 1);
    }

    #[test]
    fn a_few_mcp_tools_stay_in_every_turn() {
        let specs = vec![spec("Read", ""), spec("mcp__a__b", "")];
        let (kept, deferred) = defer(specs);
        assert_eq!(kept.len(), 2);
        assert!(deferred.is_none());
    }
}
