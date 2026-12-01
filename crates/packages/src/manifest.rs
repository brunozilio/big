use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub name: String,
    pub sha256: String,
    #[serde(default)]
    pub source: String,
    #[serde(default, rename = "ref")]
    pub reference: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub commit: String,
    #[serde(default)]
    pub base: bool,
    #[serde(default)]
    pub bundled: bool,
    #[serde(default)]
    pub installed_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    pub version: u64,
    pub packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Read {
    version: u64,
    packages: Vec<Package>,
    count: usize,
}

pub fn named(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

pub(crate) fn digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl Manifest {
    pub fn parsed(text: &str) -> Result<Manifest, String> {
        let read: Read =
            serde_json::from_str(text).map_err(|error| format!("the list of packages cannot be read: {error}"))?;
        if read.count != read.packages.len() {
            return Err("the list of packages is not complete".to_owned());
        }
        for package in &read.packages {
            if !named(&package.name) || !digest(&package.sha256) {
                return Err(format!("the list of packages has an invalid entry: {}", package.name));
            }
        }
        let packages = sorted(read.packages);
        if packages.windows(2).any(|pair| pair[0].name == pair[1].name) {
            return Err("the list of packages names a package twice".to_owned());
        }
        Ok(Manifest { version: read.version, packages })
    }

    pub fn rendered(&self) -> Result<String, String> {
        let lines = sorted(self.packages.clone())
            .iter()
            .map(serde_json::to_string)
            .collect::<Result<Vec<String>, _>>()
            .map_err(|error| error.to_string())?;
        Ok(format!("{{\"version\":{},\"packages\":[\n{}\n],\"count\":{}}}\n", self.version, lines.join(",\n"), lines.len()))
    }

    pub fn found(&self, name: &str) -> Option<&Package> {
        self.packages.iter().find(|package| package.name == name)
    }

    #[must_use]
    pub fn with(&self, package: Package) -> Vec<Package> {
        let mut packages = self.without(&package.name);
        packages.push(package);
        sorted(packages)
    }

    #[must_use]
    pub fn without(&self, name: &str) -> Vec<Package> {
        self.packages.iter().filter(|package| package.name != name).cloned().collect()
    }

    pub fn print(&self) -> String {
        let lines: Vec<String> =
            self.packages.iter().map(|package| format!("{} {}", package.name, package.sha256)).collect();
        platform::crypto::hex(&platform::crypto::sha256(lines.join("\n").as_bytes()))
    }
}

fn sorted(mut packages: Vec<Package>) -> Vec<Package> {
    packages.sort_by(|a, b| a.name.cmp(&b.name));
    packages
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(name: &str) -> Package {
        Package {
            name: name.into(),
            sha256: "a".repeat(64),
            source: "https://h/x.git".into(),
            reference: "main".into(),
            commit: "c1".into(),
            ..Package::default()
        }
    }

    #[test]
    fn each_package_is_one_line_a_shell_can_read_and_the_list_says_how_many_there_are() {
        let manifest = Manifest { version: 4, packages: vec![package("sdk"), package("content")] };
        let text = manifest.rendered().expect("text");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "{\"version\":4,\"packages\":[");
        assert!(lines[1].starts_with("{\"name\":\"content\",\"sha256\":\"aaaa"), "{text}");
        assert_eq!(lines[3], "],\"count\":2}");
        let read = Manifest::parsed(&text).expect("read");
        assert_eq!(read.packages.iter().map(|one| one.name.as_str()).collect::<Vec<_>>(), ["content", "sdk"]);
        assert_eq!(read.print(), manifest.with(package("sdk")).iter().fold(Manifest::default(), |mut all, one| {
            all.packages.push(one.clone());
            all
        }).print());
    }

    #[test]
    fn a_list_that_was_cut_or_names_something_else_is_refused() {
        for text in [
            "",
            "{\"version\":1,\"packages\":[],\"count\":1}",
            "{\"version\":1,\"packages\":[{\"name\":\"../x\",\"sha256\":\"00\"}],\"count\":1}",
        ] {
            assert!(Manifest::parsed(text).is_err(), "{text}");
        }
        let twice = Manifest { version: 1, packages: vec![package("a"), package("a")] };
        assert!(Manifest::parsed(&twice.rendered().expect("text")).is_err());
        let former = format!(
            "{{\"version\":1,\"packages\":[\n{{\"name\":\"a\",\"sha256\":\"{}\",\"bundled\":false}}\n],\"count\":1}}",
            "b".repeat(64)
        );
        assert!(!Manifest::parsed(&former).expect("read").packages[0].base);
    }
}
