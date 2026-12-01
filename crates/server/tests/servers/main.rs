#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

#[path = "../support/mod.rs"]
mod support;

mod browsers;
mod chats;
mod flows;
mod place;
mod stopping;
