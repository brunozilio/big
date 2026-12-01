use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use domain::computer::{Computer, Elsewhere};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::line::Line;
use crate::error::{ApiError, ApiResult, said};

const LONGEST_NAME: usize = 200;
const LONGEST_FOLDER: usize = 1000;
const LONGEST_INSTRUCTIONS: usize = 64_000;
const LOOKS_EVERY: Duration = Duration::from_millis(200);
const AWAY_AT_MOST: Duration = Duration::from_secs(60);
const CALL_AT_MOST: Duration = Duration::from_secs(1800);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lent {
    pub name: String,
    pub folder: String,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub shell: String,
    #[serde(default)]
    pub repository: bool,
    #[serde(default)]
    pub instructions: String,
}

fn line_of_text(text: &str, most: usize) -> String {
    text.chars().filter(|letter| !letter.is_control()).take(most).collect::<String>().trim().to_owned()
}

impl Lent {
    pub fn checked(self) -> ApiResult<Lent> {
        let lent = Lent {
            name: line_of_text(&self.name, LONGEST_NAME),
            folder: line_of_text(&self.folder, LONGEST_FOLDER),
            os: line_of_text(&self.os, LONGEST_NAME),
            shell: line_of_text(&self.shell, LONGEST_NAME),
            repository: self.repository,
            instructions: self.instructions.chars().take(LONGEST_INSTRUCTIONS).collect(),
        };
        let root = lent.folder.trim_end_matches(['/', '\\']).is_empty();
        if lent.name.is_empty() || root {
            return Err(ApiError::bad(said(
                "Say which computer and folder.",
                "Indica qué computadora y carpeta.",
                "Diga qual computador e pasta.",
            )));
        }
        Ok(lent)
    }

    pub fn label(&self) -> String {
        format!("{}: {}", self.name, self.folder)
    }

    pub fn told(&self) -> String {
        app::here::told(&json!(self))
    }
}

struct Through {
    line: Weak<Line>,
    folder: String,
}

fn failed(text: &str) -> Value {
    app::here::Here::refused(text)
}

impl Elsewhere for Through {
    fn folder(&self) -> &str {
        &self.folder
    }

    fn run(&self, tool: &str, input: &Value, stop: &AtomicBool) -> Value {
        let Some(line) = self.line.upgrade() else { return failed("the person's terminal is closed") };
        let (call, answered) = line.call(tool, input);
        let since = Instant::now();
        loop {
            match answered.recv_timeout(LOOKS_EVERY) {
                Ok(answer) => return answer,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return failed("the person's terminal is closed"),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            }
            let reason = if stop.load(Ordering::SeqCst) {
                "stopped"
            } else if line.away_for() > AWAY_AT_MOST || line.closed() {
                "the person's terminal is not connected"
            } else if since.elapsed() > CALL_AT_MOST {
                "the person's computer took too long"
            } else {
                continue;
            };
            line.give_up(call);
            return failed(reason);
        }
    }
}

pub fn of(line: &Arc<Line>) -> Option<Computer> {
    let lent = line.lent.as_ref()?;
    Some(Computer(Arc::new(Through { line: Arc::downgrade(line), folder: lent.folder.clone() })))
}
