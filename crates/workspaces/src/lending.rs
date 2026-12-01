use std::path::{Path, PathBuf};

use crate::git::Git;
use crate::{Problem, Result};

pub const HELPER: &str = "credential.helper";
const FILE: &str = concat!(brand::command!(), "-lent");

struct Loan<'a> {
    scheme: &'a str,
    host: &'a str,
    token: &'a str,
}

pub fn loan(server: &str, token: &str) -> String {
    format!("{}#{token}", server.trim_end_matches('/'))
}

fn read(loan: &str) -> Result<Loan<'_>> {
    let parts = loan.split_once('#').and_then(|(server, token)| Some((server.split_once("://")?, token)));
    let odd = |text: &str| text.is_empty() || text.contains(|letter: char| letter.is_whitespace() || "/@%".contains(letter));
    match parts {
        Some(((scheme, host), token)) if !odd(host) && !odd(token) => Ok(Loan { scheme, host, token }),
        _ => Err(Problem::Refused("the credentials of the repository are not written as they should be".into())),
    }
}

fn written(git: &Git, file: &Path, loan: &str) -> Result<()> {
    let Loan { scheme, host, token } = read(loan)?;
    let asked = format!("protocol={scheme}\nhost={host}\nusername={}\npassword={token}\n\n", brand::COMMAND);
    let path = file.as_os_str();
    git.fed(&["credential-store".as_ref(), "--file".as_ref(), path, "store".as_ref()], asked.into_bytes()).map(|_| ())
}

pub fn lend(folder: &Path, loan: &str) -> Result<()> {
    lend_as(folder, folder, loan)
}

pub(crate) fn lend_as(folder: &Path, shown: &Path, loan: &str) -> Result<()> {
    if loan.is_empty() {
        return Ok(());
    }
    let git = Git::at(folder);
    let common = crate::look::common_dir(folder)?;
    written(&git, &common.join(FILE), loan)?;
    let place = folder.canonicalize().ok().and_then(|real| common.strip_prefix(real).ok().map(|inner| shown.join(inner)));
    let helper = platform::git::lending_program(&place.unwrap_or(common).join(FILE));
    if git.maybe(&["config", "--local", "--get", HELPER]).as_deref() == Some(helper.as_str()) {
        return Ok(());
    }
    git.text(&["config", "--local", HELPER, &helper]).map(|_| ())
}

#[derive(Debug)]
pub(crate) struct Passing(Option<PathBuf>);

impl Passing {
    pub fn of(git: &Git, loan: &str) -> Result<Passing> {
        if loan.is_empty() {
            return Ok(Passing(None));
        }
        let room = platform::confine::room_of(git.dir())?;
        let file = room.join(format!("{FILE}-{}", uuid::Uuid::new_v4().simple()));
        let passing = Passing(Some(file.clone()));
        written(git, &file, loan)?;
        Ok(passing)
    }

    pub fn args(&self) -> Vec<String> {
        let helper = self.0.as_deref().map(platform::git::lending_program);
        helper.map(|helper| vec!["-c".to_owned(), format!("{HELPER}={helper}")]).unwrap_or_default()
    }
}

impl Drop for Passing {
    fn drop(&mut self) {
        if let Some(file) = &self.0 {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loan_is_kept_in_a_private_file_and_never_in_the_configuration() {
        let base = tempfile::tempdir().expect("dir");
        let folder = base.path().join("r1");
        std::fs::create_dir(&folder).expect("folder");
        Git::at(&folder).text(&["init", "--quiet"]).expect("init");
        for token in ["first-secret", "second-secret"] {
            lend(&folder, &loan("http://127.0.0.1:7420", token)).expect("lent");
            let kept = std::fs::read_to_string(folder.join(".git").join(FILE)).expect("file");
            assert_eq!(kept.lines().count(), 1);
            assert!(kept.contains(token), "{kept}");
            let config = std::fs::read_to_string(folder.join(".git/config")).expect("config");
            assert!(!config.contains(token) && config.contains("helper"), "{config}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(folder.join(".git").join(FILE)).expect("file").permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
        assert!(lend(&folder, "!sh -c x").is_err());
        assert!(lend(&folder, "http://127.0.0.1/x#t").is_err());
    }

    #[test]
    fn what_a_clone_is_told_names_a_file_that_goes_away() {
        let base = tempfile::tempdir().expect("dir");
        let passing = Passing::of(&Git::at(base.path()), &loan("http://127.0.0.1:1", "a-secret")).expect("passing");
        let told = passing.args().join(" ");
        assert!(!told.contains("a-secret"), "{told}");
        let file = passing.0.clone().expect("file");
        assert!(file.exists());
        drop(passing);
        assert!(!file.exists());
    }
}
