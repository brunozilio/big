use std::path::{Path, PathBuf};

use crate::Result;
use crate::git::{Git, joined};

const AS_THEY_ARE: &str = "* -text -eol -filter -ident -working-tree-encoding\n";

#[derive(Debug)]
pub(crate) struct Shadow {
    dir: PathBuf,
}

pub fn dir_like(dir: &Path, like: &Path) -> std::io::Result<()> {
    platform::confine::dir_like(dir, like)
}

impl Shadow {
    pub fn new(room: &Path, like: &Path, format: &str) -> Result<Shadow> {
        platform::confine::passable_dir(room)?;
        let dir = room.join(uuid::Uuid::new_v4().simple().to_string());
        let shadow = Shadow { dir: dir.clone() };
        dir_like(&dir, like)?;
        let format = format!("--object-format={}", if format.is_empty() { "sha1" } else { format });
        Git::of_shadow(&dir).text(&["init", "--quiet", "--bare", "--template=", format.as_str(), "."])?;
        let info = dir.join("info");
        dir_like(&info, like)?;
        let attributes = info.join("attributes");
        std::fs::write(&attributes, AS_THEY_ARE)?;
        platform::confine::give_like_parent(&attributes)?;
        Ok(shadow)
    }

    pub fn objects(&self) -> PathBuf {
        self.dir.join("objects")
    }

    pub fn own_index(&self) -> Result<PathBuf> {
        let dir = self.dir.join("own");
        dir_like(&dir, &self.dir)?;
        Ok(dir.join("index"))
    }

    pub fn git(&self) -> Git {
        Git::of_shadow(&self.dir)
    }

    pub fn borrowing(&self, objects: &Path) -> Result<()> {
        let info = self.dir.join("objects").join("info");
        std::fs::create_dir_all(&info)?;
        let mut line = objects.as_os_str().as_encoded_bytes().to_vec();
        line.push(b'\n');
        let file = info.join("alternates");
        std::fs::write(&file, line)?;
        platform::confine::give_like_parent(&info)?;
        Ok(platform::confine::give_like_parent(&file)?)
    }

    pub fn over(&self, folder: &Path, index: &str) -> Git {
        Git::of_shadow(folder)
            .with("GIT_DIR", &self.dir)
            .with("GIT_WORK_TREE", folder)
            .with("GIT_INDEX_FILE", self.dir.join(format!("index-{index}")))
    }

    pub fn tree<'a>(&self, folder: &Path, index: &str, paths: impl IntoIterator<Item = &'a [u8]>) -> Result<String> {
        let git = self.over(folder, index);
        let listed = joined(paths);
        if !listed.is_empty() {
            git.fed(&["update-index", "--add", "--remove", "-z", "--stdin"], listed)?;
        }
        git.text(&["write-tree"])
    }

    pub fn put(&self, folder: &Path, index: &str, tree: &str) -> Result<()> {
        let git = self.over(folder, index);
        git.text(&["read-tree", tree])?;
        git.text(&["checkout-index", "--all", "--force", "--quiet"]).map(|_| ())
    }
}

impl Drop for Shadow {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.dir) {
            tracing::warn!(%error, "a folder used to keep another one was left behind");
        }
    }
}
