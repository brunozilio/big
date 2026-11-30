use std::io::Write;
use std::process::Stdio;

use super::app::{App, Msg};

const WRITERS: [(&str, &[&str]); 4] =
    [("pbcopy", &[]), ("wl-copy", &[]), ("xclip", &["-selection", "clipboard"]), ("clip", &[])];

pub fn copy_selection(app: &App, text: String) {
    app.spawn(move |_| match copy(&text) {
        Ok(()) => Msg::Nothing,
        Err(error) => Msg::Error(error),
    });
}

fn copy(text: &str) -> Result<(), String> {
    for (program, args) in WRITERS {
        let mut command = platform::command(program);
        command.args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
        let Ok(mut child) = command.spawn() else { continue };
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes()).map_err(|error| error.to_string())?;
        }
        return match child.wait() {
            Ok(status) if status.success() => Ok(()),
            _ => Err(format!("{program} could not take the text")),
        };
    }
    Err("The text could not be copied: this system has no clipboard command.".into())
}
