use serde::{Deserialize, Serialize};

pub use super::installed::{Change, Shelf, change, everything, global, install, install_shelf, now, settle, within};
use super::reach::Reach;
pub use super::rule::{Behavior, Grant, Rule};
use super::{Call, Effect};
use crate::shell::{ShellCommand, SimpleCommand};

fn site_matches(rule: &str, host: &str) -> bool {
    match rule.strip_prefix("*.") {
        Some(parent) => host.ends_with(&format!(".{parent}")),
        None => rule == "*" || rule == host,
    }
}

fn command_matches(rule: &str, words: &[String]) -> bool {
    if rule == "*" {
        return true;
    }
    let wanted: Vec<&str> = rule.split_whitespace().collect();
    let wanted = if wanted.last() == Some(&"*") { &wanted[..wanted.len() - 1] } else { &wanted[..] };
    words.len() >= wanted.len() && wanted.iter().zip(words).all(|(want, word)| *want == word)
}

fn tool_matches(rule: &str, tool: &str) -> bool {
    match rule.strip_suffix('*') {
        Some(prefix) => tool.starts_with(prefix),
        None => rule == tool,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Allowed {
    rules: Vec<Rule>,
}

impl Allowed {
    pub fn of(rules: impl IntoIterator<Item = impl Into<Rule>>) -> Self {
        let mut allowed = Self::default();
        for rule in rules {
            allowed.add(rule);
        }
        allowed
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub fn has(&self, grant: &Grant) -> bool {
        self.rules.iter().any(|rule| rule.grant == *grant)
    }

    pub fn live(&self, now: u64, reach: &Reach) -> Self {
        Self { rules: self.rules.iter().filter(|rule| rule.active(now, reach)).cloned().collect() }
    }

    pub fn current(&self, now: u64) -> Self {
        Self { rules: self.rules.iter().filter(|rule| !rule.expired(now)).cloned().collect() }
    }

    pub fn kept(&self, now: u64) -> Self {
        Self { rules: self.rules.iter().filter(|rule| rule.kept() && !rule.expired(now)).cloned().collect() }
    }

    pub fn lasting(&self, now: u64, longest: u64) -> Self {
        let until = now.saturating_add(longest);
        let bounded = |rule: &Rule| match rule.kept() {
            true => rule.clone(),
            false => Rule { expires_at: Some(rule.expires_at.unwrap_or(until).min(until)), ..rule.clone() },
        };
        Self { rules: self.rules.iter().filter(|rule| !rule.expired(now)).map(bounded).collect() }
    }

    pub fn fleeting(&self) -> Vec<Rule> {
        self.rules.iter().filter(|rule| !rule.kept()).cloned().collect()
    }

    pub fn unconfirmed(&self) -> Self {
        Self { rules: self.rules.iter().filter(|rule| rule.behavior != Behavior::Allow).cloned().collect() }
    }

    fn put(&mut self, rule: Rule, first: bool) -> bool {
        if rule.loose() {
            return false;
        }
        let Some(grant) = rule.grant.clone().tidy() else { return false };
        let rule = Rule { grant, ..rule };
        if let Some(known) = self.rules.iter_mut().find(|known| known.same(&rule)) {
            let changed = known.behavior != rule.behavior;
            known.behavior = rule.behavior;
            return changed;
        }
        if first {
            self.rules.insert(0, rule)
        } else {
            self.rules.push(rule)
        }
        true
    }

    pub fn add(&mut self, rule: impl Into<Rule>) -> bool {
        self.put(rule.into(), false)
    }

    pub fn add_first(&mut self, rule: impl Into<Rule>) -> bool {
        self.put(rule.into(), true)
    }

    pub fn consented(&mut self, rule: Rule) -> bool {
        let Some(grant) = rule.grant.clone().tidy() else { return false };
        let rule = Rule { grant, ..rule };
        if self.rules.iter().any(|known| known.same(&rule) && known.behavior != Behavior::Allow) {
            return false;
        }
        self.rules.retain(|known| !known.same(&rule));
        self.put(rule, true)
    }

    pub fn remove(&mut self, grant: &Grant) -> bool {
        let before = self.rules.len();
        let tidy = grant.clone().tidy();
        self.rules.retain(|kept| Some(&kept.grant) != tidy.as_ref());
        before != self.rules.len()
    }

    pub fn revoke(&mut self, rule: &Rule) -> bool {
        let Some(grant) = rule.grant.clone().tidy() else { return false };
        let wanted = Rule { grant, ..rule.clone() };
        let before = self.rules.len();
        self.rules.retain(|kept| !kept.same(&wanted));
        before != self.rules.len()
    }

    fn grants(&self, behavior: Behavior) -> impl Iterator<Item = &Grant> {
        self.rules.iter().filter(move |rule| rule.behavior == behavior).map(|rule| &rule.grant)
    }

    fn site_is(&self, host: &str, behavior: Behavior) -> bool {
        let host = crate::site::site(host.trim()).unwrap_or_default();
        self.grants(behavior).any(|grant| matches!(grant, Grant::Site(site) if site_matches(site, &host)))
    }

    pub fn site_allowed(&self, host: &str) -> bool {
        self.site_is(host, Behavior::Allow)
    }

    pub fn sites(&self) -> Vec<String> {
        self.grants(Behavior::Allow)
            .filter_map(|grant| match grant {
                Grant::Site(site) => Some(site.clone()),
                _ => None,
            })
            .collect()
    }

    fn tool_is(&self, tool: &str, behavior: Behavior) -> bool {
        self.grants(behavior).any(|grant| matches!(grant, Grant::Tool(rule) if tool_matches(rule, tool)))
    }

    fn command_allowed(&self, command: &ShellCommand) -> bool {
        if command.opaque() {
            return self.grants(Behavior::Allow).any(|grant| *grant == Grant::Command("*".to_owned()));
        }
        let commands = command.commands();
        !commands.is_empty() && commands.iter().all(|simple| self.simple_allowed(simple))
    }

    fn simple_allowed(&self, simple: &str) -> bool {
        let parsed = SimpleCommand::of(simple);
        let writes = parsed.as_ref().is_none_or(|parsed| parsed.redirections.iter().any(writes_a_file));
        let words = parsed.map(|parsed| parsed.words).unwrap_or_default();
        self.grants(Behavior::Allow).any(|grant| match grant {
            Grant::Command(rule) if rule == "*" => true,
            Grant::Command(_) if writes => false,
            Grant::Command(rule) => command_matches(rule, &words),
            _ => false,
        })
    }

    fn command_is(&self, command: &ShellCommand, behavior: Behavior) -> bool {
        let rules: Vec<&str> = self
            .grants(behavior)
            .filter_map(|grant| match grant {
                Grant::Command(rule) => Some(rule.as_str()),
                _ => None,
            })
            .collect();
        if command.opaque() {
            return rules.contains(&"*");
        }
        command.commands().into_iter().any(|simple| {
            let words = SimpleCommand::of(simple).map(|parsed| parsed.words).unwrap_or_default();
            rules.iter().any(|rule| command_matches(rule, &words))
        })
    }

    fn effect_allowed(&self, effect: &Effect) -> bool {
        let browser = crate::mcp::browser_server();
        match effect {
            Effect::Exec(exec) => self.command_allowed(&exec.command),
            Effect::Net { host: Some(host) } | Effect::Fetch { host: Some(host) } => self.site_allowed(host),
            Effect::Remote { server } if *server == browser => true,
            other => !other.acts(),
        }
    }

    fn touches(&self, call: &Call<'_>, behavior: Behavior) -> bool {
        self.tool_is(call.tool, behavior)
            || call.effects.iter().any(|effect| match effect {
                Effect::Exec(exec) => self.command_is(&exec.command, behavior),
                Effect::Net { host: Some(host) } | Effect::Fetch { host: Some(host) } => self.site_is(host, behavior),
                _ => false,
            })
    }

    pub fn covers(&self, call: &Call<'_>) -> bool {
        let whole = self.tool_is(call.tool, Behavior::Allow) && !call.effects.iter().any(Effect::asked_every_time);
        whole || call.effects.iter().all(|effect| self.effect_allowed(effect))
    }

    pub fn granted(&self, call: &Call<'_>) -> bool {
        if self.touches(call, Behavior::Deny) || self.touches(call, Behavior::Ask) {
            return false;
        }
        self.tool_is(call.tool, Behavior::Allow) || (call.effects.iter().any(Effect::acts) && self.covers(call))
    }

    pub fn verdict(&self, call: &Call<'_>) -> Option<Behavior> {
        if self.touches(call, Behavior::Deny) {
            return Some(Behavior::Deny);
        }
        if self.touches(call, Behavior::Ask) {
            return Some(Behavior::Ask);
        }
        self.covers(call).then_some(Behavior::Allow)
    }

    pub fn learned(call: &Call<'_>) -> Vec<Grant> {
        let browser = crate::mcp::browser_server();
        let mut learned = Vec::new();
        if call.effects.iter().any(Effect::asked_every_time) {
            return learned;
        }
        let mut whole_tool = false;
        for effect in call.effects.iter().filter(|effect| effect.acts()) {
            match effect {
                Effect::Exec(exec) if !exec.command.opaque() => {
                    learned.extend(exec.command.commands().into_iter().map(|simple| Grant::Command(prefix(simple))));
                }
                Effect::Net { host: Some(host) } | Effect::Fetch { host: Some(host) } => {
                    learned.push(Grant::Site(host.clone()));
                }
                Effect::Remote { server } if *server == browser => {}
                Effect::Fetch { host: None } if call.effects.iter().any(is_browser) => {}
                _ => whole_tool = true,
            }
        }
        if whole_tool {
            return vec![Grant::Tool(call.tool.to_owned())];
        }
        learned
    }
}

fn writes_a_file(redirection: &crate::shell::Redirection) -> bool {
    !redirection.reads_a_file() && !matches!(redirection.target.as_str(), "/dev/null" | "&1" | "&2" | "1" | "2")
}

fn is_browser(effect: &Effect) -> bool {
    matches!(effect, Effect::Remote { server } if *server == crate::mcp::browser_server())
}

fn prefix(simple: &str) -> String {
    let words = SimpleCommand::of(simple).map(|parsed| parsed.words).unwrap_or_default();
    let mut kept: Vec<&str> = Vec::new();
    for word in &words {
        let plain = word.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'));
        if kept.len() == 2 || word.starts_with('-') || !plain {
            break;
        }
        kept.push(word);
    }
    if kept.is_empty() { simple.trim().to_owned() } else { kept.join(" ") }
}
