#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

#[path = "../support/mod.rs"]
mod support;

mod browsers;
mod chats;
mod feed;
mod flows;
mod live;
mod place;
mod scaling;
mod steps;
mod stopping;
mod waking;
