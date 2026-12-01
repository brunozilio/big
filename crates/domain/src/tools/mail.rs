use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::inbox::{Notice, SESSION_SOURCE};
use crate::label::Read;

pub const MESSAGE: &str = "message";
pub const FROM: &str = "from";
pub const REPLY_TO: &str = "reply_to";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Me {
    pub item: Option<String>,
    pub session: String,
    pub owner: Option<String>,
    pub circle: Vec<String>,
    pub reads: Vec<Read>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Correspondent {
    pub id: String,
    pub title: String,
    pub goal: String,
    pub application: String,
    pub workflow: String,
    pub branch: String,
    pub step: String,
    pub state: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Letter {
    pub id: String,
    pub from: String,
    pub title: String,
    pub text: String,
    pub reply_to: Option<String>,
    pub reads: Vec<Read>,
}

impl Letter {
    pub fn notice(&self) -> Notice {
        let title = self.title.replace('[', "(").replace(']', ")");
        let mut notice = Notice::new(format!("{SESSION_SOURCE}{title}"), self.text.clone());
        notice.meta.push((MESSAGE.to_owned(), self.id.clone()));
        notice.meta.push((FROM.to_owned(), self.from.clone()));
        if let Some(reply_to) = &self.reply_to {
            notice.meta.push((REPLY_TO.to_owned(), reply_to.clone()));
        }
        notice
    }
}

pub fn shown_in(texts: impl IntoIterator<Item = String>, id: &str) -> bool {
    let mark = format!("{MESSAGE}=\"{id}\"");
    texts.into_iter().any(|text| text.contains(&mark))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing<'a> {
    pub to: &'a str,
    pub text: &'a str,
    pub reply_to: Option<&'a str>,
}

pub fn related(found: &[Correspondent]) -> String {
    let lines: Vec<String> = found
        .iter()
        .map(|one| {
            let place = [one.application.as_str(), one.branch.as_str(), one.step.as_str(), one.state.as_str()];
            let place: Vec<&str> = place.into_iter().filter(|text| !text.is_empty()).collect();
            format!("- {} (id {}; {})", one.title, one.id, place.join(", "))
        })
        .collect();
    format!(
        "# Other tasks related to this one\nMessage one with SendMessage (`to` its id) when your work touches theirs, \
         to ask or to tell what changes for them.\n{}",
        lines.join("\n")
    )
}

pub trait Mail: Send + Sync {
    fn others(&self, me: &Me, query: &str) -> Result<Vec<Correspondent>, String>;
    fn send(&self, me: &Me, outgoing: &Outgoing<'_>) -> Result<String, String>;
    fn take(&self, me: &Me, holder: &str) -> Vec<Letter>;
    fn read(&self, holder: &str, ids: &[String]);
}

#[derive(Clone)]
pub struct HostMail(pub Arc<dyn Mail>);

impl std::fmt::Debug for HostMail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostMail")
    }
}

impl PartialEq for HostMail {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_says_who_sent_it_even_when_the_title_has_brackets() {
        let letter = Letter { id: "m1".into(), from: "i1".into(), title: "Fix [api] login".into(), ..Letter::default() };
        assert_eq!(letter.notice().source, "session Fix (api) login");
    }
}
