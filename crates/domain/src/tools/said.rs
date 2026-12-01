use serde::{Deserialize, Serialize};

use crate::mail::{MESSAGE, shown_in};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Said {
    pub id: String,
    pub text: String,
    pub due: Option<i64>,
}

impl Said {
    pub fn now(text: impl Into<String>) -> Self {
        Self { id: uuid::Uuid::new_v4().to_string(), text: text.into(), due: None }
    }

    pub fn told(&self) -> String {
        let (mark, text) = (format!("{MESSAGE}=\"{}\"", self.id), &self.text);
        match self.due {
            Some(_) => format!("The wakeup you asked for ({mark}):\n{text}"),
            None => format!("The user sent this message while you were working ({mark}):\n{text}"),
        }
    }

    pub fn shown_in(&self, texts: impl IntoIterator<Item = String>) -> bool {
        shown_in(texts, &self.id)
    }
}

pub fn together(said: &[Said]) -> (String, String) {
    let told: Vec<String> = said.iter().map(Said::told).collect();
    let texts: Vec<&str> = said.iter().map(|said| said.text.as_str()).collect();
    (told.join("\n\n"), texts.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_said_is_known_again_where_it_was_told() {
        let (one, other) = (Said::now("and the tests"), Said::now("and the docs"));
        assert!(one.shown_in([other.told(), one.told()]) && !one.shown_in([other.told()]));
        let (told, shown) = together(&[one.clone(), other.clone()]);
        assert!(one.shown_in([told.clone()]) && other.shown_in([told]));
        assert_eq!(shown, "and the tests\n\nand the docs");
    }
}
