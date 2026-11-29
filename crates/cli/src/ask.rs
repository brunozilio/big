use std::io::{BufRead, Write};

use app::{AgentAsk, AskKind, Decision, PermissionMode};
use serde_json::Value;

pub fn read_line(prompt: &str) -> Option<String> {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(prompt.as_bytes());
    let _ = out.flush();
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line.trim_end_matches(['\n', '\r']).to_owned()),
    }
}

pub fn decide(ask: &AgentAsk) -> Decision {
    decided(ask, &mut |prompt| read_line(prompt))
}

pub fn decided(ask: &AgentAsk, read: &mut dyn FnMut(&str) -> Option<String>) -> Decision {
    match &ask.kind {
        AskKind::Permission { tool, subject, rememberable, .. } => {
            let always = if *rememberable { "/a(lways)" } else { "" };
            let said = read(&format!("? allow {tool}: {subject} [y/n{always}] ")).unwrap_or_default();
            match said.trim().to_ascii_lowercase().as_str() {
                "y" | "yes" | "s" | "sim" => Decision::Allow,
                "a" | "always" if *rememberable => Decision::AllowAlways,
                "" | "n" | "no" | "nao" | "não" => Decision::Deny,
                other => Decision::DenyWith(other.to_owned()),
            }
        }
        AskKind::Plan { plan } => {
            let said = read(&format!("{plan}\n? approve this plan [y/n] ")).unwrap_or_default();
            match said.trim().to_ascii_lowercase().as_str() {
                "y" | "yes" | "s" | "sim" => Decision::Approve(PermissionMode::Auto),
                "" | "n" | "no" | "nao" | "não" => Decision::Deny,
                other => Decision::DenyWith(other.to_owned()),
            }
        }
        AskKind::Questions(questions) => {
            let mut answers = Vec::new();
            for question in questions {
                let listed: Vec<String> = question
                    .options
                    .iter()
                    .enumerate()
                    .map(|(at, choice)| format!("  {}. {}", at + 1, choice.label))
                    .collect();
                let many = if question.multi { " (numbers, comma separated)" } else { "" };
                let prompt = format!("? {}\n{}\n> {many}", question.text, listed.join("\n"));
                let Some(said) = read(&prompt) else { return Decision::Deny };
                let picked: Vec<usize> = said
                    .split(',')
                    .filter_map(|part| part.trim().parse::<usize>().ok())
                    .filter(|number| (1..=question.options.len()).contains(number))
                    .map(|number| number - 1)
                    .collect();
                answers.push(picked);
            }
            Decision::Answer(answers)
        }
    }
}

pub fn buttons(view: &Value) -> Vec<String> {
    let blocks = match view {
        Value::Array(blocks) => blocks.clone(),
        Value::Null => Vec::new(),
        other => vec![other.clone()],
    };
    blocks
        .iter()
        .filter(|block| block["type"] == "actions")
        .flat_map(|block| block["buttons"].as_array().cloned().unwrap_or_default())
        .filter_map(|button| button["id"].as_str().map(str::to_owned))
        .collect()
}

pub fn human(view: &Value, read: &mut dyn FnMut(&str) -> Option<String>) -> Option<(String, Value)> {
    let offered = buttons(view);
    let listed = offered.iter().enumerate().map(|(at, id)| format!("{}. {id}", at + 1)).collect::<Vec<_>>().join("  ");
    let said = read(&format!("? action {listed} (empty leaves it waiting) "))?;
    let said = said.trim();
    if said.is_empty() {
        return None;
    }
    let action = said.parse::<usize>().ok().and_then(|number| offered.get(number.wrapping_sub(1)).cloned());
    let action = action.unwrap_or_else(|| said.to_owned());
    loop {
        let typed = read("? payload as JSON (empty: {}) ")?;
        if typed.trim().is_empty() {
            return Some((action, Value::Object(serde_json::Map::new())));
        }
        if let Ok(payload) = serde_json::from_str(&typed) {
            return Some((action, payload));
        }
    }
}

#[cfg(test)]
mod tests {
    use app::AskId;
    use domain::{Choice, Question};

    use super::*;

    fn ask(kind: AskKind) -> AgentAsk {
        AgentAsk { id: AskId("a1".into()), kind }
    }

    fn answered(kind: AskKind, replies: &[&str]) -> Decision {
        let mut replies = replies.iter().map(|reply| (*reply).to_owned());
        decided(&ask(kind), &mut |_| replies.next())
    }

    #[test]
    fn a_permission_is_allowed_denied_or_remembered_by_what_is_typed() {
        let permission = |rememberable| AskKind::Permission {
            tool: "Bash".into(),
            subject: "ls".into(),
            rememberable,
            disclosed: Default::default(),
        };
        assert_eq!(answered(permission(false), &["y"]), Decision::Allow);
        assert_eq!(answered(permission(true), &["a"]), Decision::AllowAlways);
        assert_eq!(answered(permission(false), &[""]), Decision::Deny);
        assert_eq!(answered(permission(false), &["use git"]), Decision::DenyWith("use git".into()));
    }

    #[test]
    fn a_person_picks_a_declared_action_by_number_or_name_and_may_send_a_payload() {
        let view = serde_json::json!([{ "type": "text" }, { "type": "actions", "buttons": [{ "id": "approve" }, { "id": "reject" }] }]);
        assert_eq!(buttons(&view), ["approve", "reject"]);
        let mut replies = ["2", "nope", r#"{"why":"x"}"#].into_iter().map(str::to_owned);
        let picked = human(&view, &mut |_| replies.next());
        assert_eq!(picked, Some(("reject".to_owned(), serde_json::json!({ "why": "x" }))));
        let mut empty = [""].into_iter().map(str::to_owned);
        assert_eq!(human(&view, &mut |_| empty.next()), None);
    }

    #[test]
    fn questions_take_the_numbers_of_the_chosen_options() {
        let choice = |label: &str| Choice { label: label.into(), description: String::new() };
        let question =
            Question { header: "h".into(), text: "qual?".into(), options: vec![choice("a"), choice("b")], multi: true };
        assert_eq!(answered(AskKind::Questions(vec![question]), &["2, 1, 9"]), Decision::Answer(vec![vec![1, 0]]));
    }
}
