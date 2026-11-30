use std::time::Instant;

use super::attach::Attachments;
use super::input::Input;
use super::pastes::Pastes;

#[derive(Default)]
pub struct PromptState {
    pub input: Input,
    pub pastes: Pastes,
    pub attachments: Attachments,
    pub suggestion: usize,
    pub clear_armed: Option<Instant>,
}

impl PromptState {
    pub fn forget_the_conversation(&mut self) {
        self.pastes = Pastes::default();
        self.attachments = Attachments::default();
    }

    pub fn put_back(&mut self, mut text: String) {
        if !self.input.is_empty() {
            text = format!("{text}\n\n{}", self.input.text());
        }
        self.input.set(&text);
    }
}
