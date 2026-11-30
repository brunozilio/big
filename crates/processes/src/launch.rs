use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use super::framing::Framing;

pub const IDLE: Duration = Duration::from_secs(10 * 60);
pub const RETRY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Message {
    pub method: String,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub notify: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    #[serde(default)]
    pub result: Value,
    #[serde(default)]
    pub each: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keep {
    pub method: String,
    pub by: String,
    #[serde(default = "most_kept")]
    pub most: usize,
}

const fn most_kept() -> usize {
    256
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ready {
    pub http: String,
    #[serde(default = "ready_seconds")]
    pub seconds: u64,
}

const fn ready_seconds() -> u64 {
    60
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Protocol {
    #[default]
    JsonRpc,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Launch {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub cwd: PathBuf,
    #[serde(default)]
    pub framing: Option<Framing>,
    #[serde(default)]
    pub protocol: Protocol,
    #[serde(default)]
    pub opening: Vec<Message>,
    #[serde(default)]
    pub closing: Vec<Message>,
    #[serde(default)]
    pub answers: BTreeMap<String, Answer>,
    #[serde(default)]
    pub keep: Vec<Keep>,
    #[serde(default)]
    pub idle_seconds: Option<u64>,
    #[serde(default)]
    pub cools_under_pressure: bool,
    #[serde(default)]
    pub retry_seconds: Option<u64>,
    #[serde(default)]
    pub port: bool,
    #[serde(default)]
    pub ready: Option<Ready>,
}

pub const TAKEN: [&str; 3] = ["key", "shared", "waitMs"];

impl Launch {
    pub fn read(options: &Value) -> Result<Self, String> {
        let mut fields = options.as_object().cloned().ok_or("the start options must be an object")?;
        for taken in TAKEN {
            fields.remove(taken);
        }
        serde_json::from_value(Value::Object(fields)).map_err(|error| format!("the start options: {error}"))
    }

    pub fn idle(&self) -> Duration {
        self.idle_seconds.map_or(IDLE, Duration::from_secs)
    }

    pub fn retry(&self) -> Duration {
        self.retry_seconds.map_or(RETRY, Duration::from_secs)
    }

    pub fn with_port(&self, port: u16) -> Self {
        let put = |text: &String| text.replace("{port}", &port.to_string());
        Self {
            args: self.args.iter().map(put).collect(),
            env: self.env.iter().map(|(key, value)| (key.clone(), put(value))).collect(),
            ..self.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_options_a_plugin_gives_read_with_their_defaults() {
        let launch = Launch::read(&json!({
            "key": "k", "shared": true, "waitMs": 0, "command": "srv", "args": ["--port", "{port}"],
            "env": { "ADDR": "127.0.0.1:{port}" }, "cwd": "/w", "framing": "content-length",
            "opening": [{ "method": "hello", "params": { "a": 1 } }, { "method": "ready", "notify": true }],
            "answers": { "config": { "each": "items" } }, "keep": [{ "method": "said", "by": "uri" }],
            "port": true
        }))
        .expect("read");
        assert_eq!(launch.framing, Some(Framing::ContentLength));
        assert_eq!((launch.idle(), launch.retry()), (IDLE, RETRY));
        assert!(launch.opening[1].notify && !launch.opening[0].notify);
        assert_eq!(launch.keep[0].most, 256);
        let ported = launch.with_port(4100);
        assert_eq!(ported.args, ["--port", "4100"]);
        assert_eq!(ported.env["ADDR"], "127.0.0.1:4100");
        assert!(Launch::read(&json!({ "command": "srv", "cwd": "/w", "framing": "xml" })).is_err());
        assert!(Launch::read(&json!({ "command": "srv", "cwd": "/w", "teleport": true })).is_err());
        assert!(Launch::read(&json!("srv")).is_err());
    }
}
