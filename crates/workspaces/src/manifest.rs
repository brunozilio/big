use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Plain,
    Linked,
    Repository,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Excluded {
    pub ignored: Vec<String>,
    pub secret: Vec<String>,
    pub more: usize,
}

impl Part {
    pub fn from_remote(&self) -> bool {
        self.path.is_empty() && self.remote.is_some()
    }
}

impl Excluded {
    pub fn is_empty(&self) -> bool {
        self.ignored.is_empty() && self.secret.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub path: String,
    pub kind: Kind,
    pub format: String,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub refs: Vec<(String, String)>,
    pub stashes: Vec<(String, String)>,
    pub raw: String,
    pub deleted: String,
    pub state: Option<String>,
    pub staged: String,
    pub needs: Vec<String>,
    pub remote: Option<String>,
    pub config: Vec<(String, String)>,
    pub excluded: Excluded,
    pub clean: bool,
    pub pushed: bool,
    pub pack: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub fingerprint: String,
    pub parts: Vec<Part>,
}

impl Manifest {
    pub fn pristine(&self) -> bool {
        match self.parts.as_slice() {
            [only] => only.kind == Kind::Repository && only.remote.is_some() && only.clean && only.pushed,
            _ => false,
        }
    }

    pub fn excluded(&self) -> Excluded {
        let mut all = Excluded::default();
        for part in &self.parts {
            let within = |name: &String| if part.path.is_empty() { name.clone() } else { format!("{}/{name}", part.path) };
            all.ignored.extend(part.excluded.ignored.iter().map(within));
            all.secret.extend(part.excluded.secret.iter().map(within));
            all.more += part.excluded.more;
        }
        all
    }
}
