use super::app::App;
use super::commands::{self, Command};

impl App {
    pub fn submit(&mut self) {
        let text = self.prompt.input.text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.prompt.input.set(&text);
        self.prompt.input.take();
        self.prompt.suggestion = 0;
        if let Some(command) = Command::parse(&text) {
            return commands::run(self, command);
        }
        if super::slash::refused(self, &text) {
            return;
        }
        if self.busy() {
            return self.steer(&text);
        }
        self.send(text);
    }
}

#[cfg(test)]
#[path = "submit_tests.rs"]
mod tests;
