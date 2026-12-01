pub mod api;
pub mod lent;
pub mod link;
pub mod login;
pub mod local;
pub mod tokens;

use std::path::Path;

use serde::{Deserialize, Serialize};

pub use api::Api;

const FILE: &str = "servers.json";
pub const HERE: &str = "local";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<String>,
    #[serde(default)]
    pub servers: Vec<Server>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lent: Vec<Folder>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub server: String,
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    pub url: String,
    #[serde(default)]
    pub person: String,
}

impl Known {
    pub fn read(data: &Path) -> Known {
        let text = std::fs::read_to_string(data.join(FILE)).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn write(&self, data: &Path) -> Result<(), String> {
        let path = data.join(FILE);
        let told = |error: &dyn std::fmt::Display| format!("{}: {error}", path.display());
        std::fs::create_dir_all(data).map_err(|error| told(&error))?;
        let text = serde_json::to_string_pretty(self).map_err(|error| told(&error))?;
        platform::private_file::replace(&path, text.as_bytes()).map_err(|error| told(&error))
    }

    pub fn add(&mut self, url: &str, person: &str) {
        self.servers.retain(|server| server.url != url);
        self.servers.push(Server { url: url.to_owned(), person: person.to_owned() });
    }

    pub fn remove(&mut self, url: &str) {
        self.servers.retain(|server| server.url != url);
        self.lent.retain(|lent| lent.server != url);
        self.chosen = self.chosen.take().filter(|chosen| chosen != url);
    }

    pub fn lends(&self, server: &str, folder: &str) -> bool {
        self.lent.iter().any(|lent| lent.server == server && lent.folder == folder)
    }

    pub fn lend(&mut self, server: &str, folder: &str) {
        if !self.lends(server, folder) {
            self.lent.push(Folder { server: server.to_owned(), folder: folder.to_owned() });
        }
    }

    pub fn found(&self, wanted: &str) -> Result<String, String> {
        if let Ok(url) = address(wanted)
            && self.servers.iter().any(|server| server.url == url)
        {
            return Ok(url);
        }
        let near: Vec<&Server> = self.servers.iter().filter(|server| host(&server.url) == wanted).collect();
        match near.as_slice() {
            [only] => Ok(only.url.clone()),
            _ => Err(format!("not signed in to {wanted}; run `{} login {wanted}`", brand::COMMAND)),
        }
    }
}

pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split('/').next().unwrap_or(rest)
}

pub fn address(given: &str) -> Result<String, String> {
    let given = given.trim().trim_end_matches('/');
    let url = if given.contains("://") { given.to_owned() } else { format!("https://{given}") };
    let parsed = reqwest::Url::parse(&url).map_err(|error| format!("{given}: {error}"))?;
    let this_computer = matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if parsed.scheme() == "https" || (parsed.scheme() == "http" && this_computer) {
        Ok(url)
    } else {
        Err(format!("{given} must start with https://"))
    }
}

#[derive(Debug, Clone, Default, clap::Args)]
pub struct Where {
    #[arg(long, global = true, value_name = "ADDRESS", help = "The server to use, or `local` for this computer (see `servers`)")]
    pub server: Option<String>,
}

pub fn reach(wanted: &Where, data: &Path) -> Result<Api, String> {
    let home = std::env::home_dir().unwrap_or_else(|| data.to_path_buf());
    reach_from(wanted, data, &home)
}

pub fn reach_from(wanted: &Where, data: &Path, folder: &Path) -> Result<Api, String> {
    let known = Known::read(data);
    let named = wanted.server.clone().or_else(|| known.chosen.clone());
    match named.as_deref() {
        None | Some(HERE) => local::api(data, folder),
        Some(named) => {
            let url = known.found(named)?;
            let token = tokens::read(data, &url)
                .ok_or_else(|| format!("not signed in to {url}; run `{} login {url}`", brand::COMMAND))?;
            Api::at(&url, &token, false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_https_unless_it_is_this_computer() {
        assert_eq!(address("big.acme.com/").as_deref(), Ok("https://big.acme.com"));
        assert_eq!(address("https://acme.com/big/").as_deref(), Ok("https://acme.com/big"));
        assert_eq!(address("http://127.0.0.1:7420").as_deref(), Ok("http://127.0.0.1:7420"));
        assert!(address("http://big.acme.com").is_err());
        assert!(address("ftp://big.acme.com").is_err());
    }

    #[test]
    fn a_known_server_is_found_by_its_address_or_host_and_forgotten_with_the_choice() {
        let data = tempfile::tempdir().expect("data");
        let mut known = Known::default();
        known.add("https://big.acme.com", "ana@acme.com");
        known.add("https://big.acme.com", "ana@acme.com");
        known.chosen = Some("https://big.acme.com".into());
        known.write(data.path()).expect("written");
        let mut read = Known::read(data.path());
        assert_eq!(read, known);
        assert_eq!(read.servers.len(), 1);
        assert_eq!(read.found("big.acme.com").as_deref(), Ok("https://big.acme.com"));
        assert_eq!(read.found("https://big.acme.com/").as_deref(), Ok("https://big.acme.com"));
        assert!(read.found("other.com").is_err());
        read.lend("https://big.acme.com", "/repo");
        assert!(read.lends("https://big.acme.com", "/repo") && !read.lends("https://big.acme.com", "/other"));
        read.remove("https://big.acme.com");
        assert_eq!(read, Known::default());
    }
}
