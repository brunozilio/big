use sha2::{Digest, Sha256};

use crate::body::hex;
use crate::folder::Folder;
use crate::storage::Backend;
use crate::{Failure, Key, Objects, Put, Result};

impl Objects {
    pub fn adopt(&self, spaces: &[&str], content_type: &dyn Fn(&str) -> String) -> Result<usize> {
        let Backend::Remote(remote) = &self.backend else { return Ok(0) };
        let digest = hex(&Sha256::digest(remote.identity().as_bytes()));
        let marker = self.here.internal().join(format!("adopted-{}", &digest[..16]));
        if marker.exists() {
            return Ok(0);
        }
        let mut adopted = 0;
        for space in spaces {
            let (last, first): (Vec<Key>, Vec<Key>) =
                self.here.keys(space)?.into_iter().partition(|key| key.name() == "meta.json");
            for key in first.into_iter().chain(last) {
                adopted += usize::from(self.adopt_one(&self.here, &key, content_type(key.name()))?);
            }
        }
        platform::private_file::replace(&marker, b"1")?;
        Ok(adopted)
    }

    fn adopt_one(&self, here: &Folder, key: &Key, content_type: String) -> Result<bool> {
        let mut file = match std::fs::File::open(here.path(key)) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let mut spool = self.spool()?;
        spool.copy(&mut file, u64::MAX)?;
        match self.now().put(key, spool.finish()?, Put::of(content_type).if_absent()) {
            Ok(_) => Ok(true),
            Err(Failure::Exists) => Ok(false),
            Err(error) => Err(error),
        }
    }
}
