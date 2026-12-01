use std::io::{BufRead, Write};
use std::process::ExitCode;
use std::time::Duration;

use crate::http::{exchange, place};

const WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, clap::Args)]
pub struct Args {
    lent: std::path::PathBuf,
    operation: String,
}

fn encoded(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => char::from(byte).to_string(),
            other => format!("%{other:02X}"),
        })
        .collect()
}

pub fn asked(lines: impl Iterator<Item = String>) -> String {
    let mut fields = std::collections::HashMap::new();
    for line in lines {
        if let Some((key, value)) = line.split_once('=') {
            fields.insert(key.to_owned(), value.to_owned());
        }
    }
    let protocol = fields.get("protocol").map_or("https", String::as_str);
    let host = fields.get("host").map_or("", String::as_str);
    let path = fields.get("path").map_or(String::new(), |path| format!("/{path}"));
    format!("{protocol}://{host}{path}")
}

#[derive(Debug, PartialEq, Eq)]
struct Lent {
    server: String,
    token: String,
}

fn lent(kept: &str) -> Option<Lent> {
    let (scheme, rest) = kept.lines().next()?.split_once("://")?;
    let (person, host) = rest.split_once('@')?;
    let (_, token) = person.split_once(':')?;
    let token = token.to_owned();
    Some(Lent { server: format!("{scheme}://{}", host.trim().replace("%3a", ":").replace("%3A", ":")), token })
}

pub fn run(args: Args) -> Result<ExitCode, String> {
    if args.operation != "get" {
        return Ok(ExitCode::SUCCESS);
    }
    let stdin = std::io::stdin();
    let lines = stdin.lock().lines().map_while(Result::ok).take_while(|line| !line.is_empty());
    let wanted = asked(lines);
    let Some(lent) = lent(&std::fs::read_to_string(&args.lent).unwrap_or_default()) else {
        return Ok(ExitCode::SUCCESS);
    };
    let url = format!("{}{}?url={}", lent.server, server::CREDENTIALS_PATH, encoded(&wanted));
    let bearer = format!("Bearer {}", lent.token);
    let reply = exchange(&place(&url)?, "GET", &[("Authorization", &bearer)], "", WAIT)?;
    if reply.code != 200 {
        return Ok(ExitCode::SUCCESS);
    }
    let mut out = std::io::stdout().lock();
    out.write_all(reply.body.as_bytes()).map_err(|error| error.to_string())?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_lent_is_read_from_the_file() {
        let wanted = Lent { server: "http://127.0.0.1:7420".into(), token: "abc".into() };
        assert_eq!(lent("http://big:abc@127.0.0.1:7420\nhttp://big:old@127.0.0.1:1\n"), Some(wanted));
        let encoded = lent("http://big:abc@127.0.0.1%3a7420\n").map(|lent| lent.server);
        assert_eq!(encoded.as_deref(), Some("http://127.0.0.1:7420"));
        assert_eq!(lent(""), None);
        assert_eq!(lent("http://127.0.0.1"), None);
    }

    #[test]
    fn what_git_asks_becomes_an_address() {
        let lines = ["protocol=https", "host=github.com", "path=acme/loja.git"].map(str::to_owned);
        assert_eq!(asked(lines.into_iter()), "https://github.com/acme/loja.git");
        assert_eq!(encoded("https://a/b c"), "https%3A%2F%2Fa%2Fb%20c");
    }
}
