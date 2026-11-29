pub mod follow_through;
pub mod schedules;
pub mod shell;
pub mod web;

use crate::agent::Review;

pub fn reviewers() -> Vec<Box<dyn Review>> {
    follow_through::review::reviewers()
}
