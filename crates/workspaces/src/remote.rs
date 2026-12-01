use std::path::Path;

pub fn without_secrets(remote: &str) -> String {
    let Ok(mut url) = url::Url::parse(remote) else { return remote.to_owned() };
    if !matches!(url.scheme(), "http" | "https") {
        return remote.to_owned();
    }
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.to_string()
}

fn plain(remote: &str) -> String {
    let remote = without_secrets(remote.trim());
    let remote = remote.strip_prefix("file://").unwrap_or(&remote);
    let remote = remote.trim_end_matches('/');
    remote.strip_suffix(".git").unwrap_or(remote).to_owned()
}

pub fn same(one: &str, other: &str) -> bool {
    plain(one) == plain(other)
}

pub fn reachable(remote: &str) -> bool {
    let remote = remote.trim();
    !remote.is_empty() && !remote.starts_with('-') && !remote.contains("::") && {
        let scheme = url::Url::parse(remote).map(|url| url.scheme().to_owned()).unwrap_or_default();
        matches!(scheme.as_str(), "https" | "http" | "ssh" | "file") || scp(remote) || Path::new(remote).is_absolute()
    }
}

fn scp(remote: &str) -> bool {
    remote.split_once(':').is_some_and(|(host, path)| host.contains('@') && !host.contains('/') && !path.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_is_recorded_without_its_password_and_found_again_whatever_its_spelling() {
        assert_eq!(without_secrets("https://ana:tok@code.test/a/b.git"), "https://code.test/a/b.git");
        assert!(same("https://ana:tok@code.test/a/b.git", "https://code.test/a/b/"));
        assert!(!same("https://code.test/a/b", "https://code.test/a/c"));
        assert!(same("file:///x/y.git", "/x/y"));
    }

    #[test]
    fn a_remote_that_could_run_something_is_never_used() {
        for bad in ["ext::sh -c x", "--upload-pack=x", "", "relative/path", "fd::3"] {
            assert!(!reachable(bad), "{bad}");
        }
        for good in ["https://code.test/a", "git@code.test:a/b.git", "ssh://git@code.test/a", "/srv/a.git"] {
            assert!(reachable(good), "{good}");
        }
    }
}
