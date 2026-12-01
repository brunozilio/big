use std::net::{IpAddr, ToSocketAddrs};
use std::path::Path;

use platform::guard::{Range, blocked, ranges_of};

use crate::git::Git;
use crate::{Problem, Result};

const NEVER_REACHED: &str = "loopback, link_local";
const HTTPS: u16 = 443;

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

#[derive(Debug, Clone, Default)]
struct Rules {
    hosts: Vec<String>,
    ranges: Vec<Range>,
    proxied: bool,
}

impl Rules {
    fn of_several() -> Rules {
        let network = platform::network::Configured::from_pairs(brand::section("network"));
        let hosts = brand::workspaces::REMOTE_HOSTS.get().split([',', ' ']).map(str::trim);
        Rules {
            hosts: hosts.filter(|host| !host.is_empty()).map(str::to_lowercase).collect(),
            ranges: ranges_of(&format!("{NEVER_REACHED}, {}", brand::network::BLOCKED.get())),
            proxied: platform::network::Settings::shared(network).proxied(),
        }
    }

    fn named(&self, host: &str) -> bool {
        let under = |known: &String| host.strip_suffix(known.as_str()).is_some_and(|rest| rest.ends_with('.'));
        self.hosts.is_empty() || self.hosts.iter().any(|known| known == host || under(known))
    }
}

fn refused(remote: &str) -> Problem {
    Problem::Refused(format!("{} cannot be cloned", without_secrets(remote)))
}

fn place(remote: &str, rules: &Rules) -> Option<(String, u16)> {
    let url = url::Url::parse(remote.trim()).ok().filter(|url| url.scheme() == "https")?;
    let host = url.host_str()?.trim_end_matches('.').to_lowercase();
    let local = host == "localhost" || host.ends_with(".localhost");
    (!host.is_empty() && !local && rules.named(&host)).then(|| (host, url.port().unwrap_or(HTTPS)))
}

fn literal(host: &str) -> bool {
    host.starts_with('[') || host.parse::<IpAddr>().is_ok()
}

fn written(ip: &IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    }
}

fn addresses(host: &str, port: u16) -> Vec<IpAddr> {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(literal) = bare.parse::<IpAddr>() {
        return vec![literal];
    }
    let found = (bare, port).to_socket_addrs().into_iter().flatten().map(|found| found.ip());
    found.collect()
}

fn outside(found: &[IpAddr], rules: &Rules) -> bool {
    !found.iter().any(|ip| blocked(*ip, &rules.ranges))
}

fn routed(remote: &str, rules: &Rules) -> Result<Vec<String>> {
    let (host, port) = place(remote, rules).ok_or_else(|| refused(remote))?;
    let found = addresses(&host, port);
    if !outside(&found, rules) || (found.is_empty() && !rules.proxied) {
        return Err(refused(remote));
    }
    let mut settings =
        vec!["protocol.allow=never".to_owned(), "protocol.https.allow=always".to_owned(), "http.followRedirects=false".to_owned()];
    if !rules.proxied && !literal(&host) {
        let listed: Vec<String> = found.iter().map(written).collect();
        settings.push(format!("http.curloptResolve={host}:{port}:{}", listed.join(",")));
    }
    Ok(settings.into_iter().flat_map(|setting| ["-c".to_owned(), setting]).collect())
}

pub fn checked(remote: &str) -> Result<()> {
    if !brand::tenants::several() {
        return if reachable(remote) { Ok(()) } else { Err(refused(remote)) };
    }
    let rules = Rules::of_several();
    let (host, port) = place(remote, &rules).ok_or_else(|| refused(remote))?;
    if outside(&addresses(&host, port), &rules) { Ok(()) } else { Err(refused(remote)) }
}

pub(crate) fn route(remote: &str) -> Result<Vec<String>> {
    if brand::tenants::several() {
        return routed(remote, &Rules::of_several());
    }
    if reachable(remote) { Ok(Vec::new()) } else { Err(refused(remote)) }
}

fn astray() -> Problem {
    Problem::Refused("the repository fetches from somewhere other than its origin".into())
}

fn routes(git: &Git, asked: &[&str]) -> Result<Vec<String>> {
    let listed = git.maybe(asked).unwrap_or_default();
    let mut routes = Vec::new();
    for remote in listed.lines() {
        routes.extend(route(remote)?);
    }
    if routes.is_empty() { Err(refused(&listed)) } else { Ok(routes) }
}

pub(crate) fn route_of(git: &Git) -> Result<Vec<String>> {
    if !brand::tenants::several() {
        return Ok(Vec::new());
    }
    if platform::git::goes_astray(git.dir()) {
        return Err(astray());
    }
    routes(git, &["remote", "get-url", "--all", "origin"])
}

pub fn reaching(folder: &Path) -> Result<Vec<String>> {
    route_of(&Git::at(folder))
}

pub fn pushing(folder: &Path) -> Result<Vec<String>> {
    if !brand::tenants::several() {
        return Ok(Vec::new());
    }
    let git = Git::at(folder);
    let mut routes = route_of(&git)?;
    routes.extend(self::routes(&git, &["remote", "get-url", "--push", "--all", "origin"])?);
    Ok(routes)
}

pub fn lazily(folder: &Path) -> Option<Vec<(String, String)>> {
    let route = routes(&Git::of_shadow(folder), &["remote", "get-url", "--all", "origin"]).ok()?;
    let settings = route.into_iter().filter(|word| word != "-c");
    Some(settings.filter_map(|one| one.split_once('=').map(|(key, value)| (key.to_owned(), value.to_owned()))).collect())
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

    fn rules() -> Rules {
        Rules { hosts: Vec::new(), ranges: ranges_of(NEVER_REACHED), proxied: false }
    }

    #[test]
    fn with_several_people_only_https_outside_this_machine_is_cloned() {
        let bad = [
            "file:///etc", "/srv/a.git", "http://1.1.1.1/a", "git@code.test:a/b.git", "ssh://git@code.test/a", "git://code.test/a",
            "https://127.0.0.1/a", "https://localhost/a", "https://LOCALHOST./a", "https://[::1]/a", "https://2130706433/a",
            "https://169.254.169.254/a", "https://[::ffff:169.254.169.254]/a", "https://0.0.0.0/a", "ext::sh -c x", "",
            "https://no-such-host.invalid/a",
        ];
        for remote in bad {
            assert!(routed(remote, &rules()).is_err(), "{remote}");
        }
        let route = routed("https://1.1.1.1/a.git", &rules()).expect("outside");
        assert!(route.contains(&"http.followRedirects=false".to_owned()), "{route:?}");
        assert!(route.contains(&"protocol.allow=never".to_owned()), "{route:?}");
        let private = Rules { ranges: ranges_of("private"), ..rules() };
        assert!(routed("https://10.0.0.5/a", &private).is_err());
        assert!(routed("https://10.0.0.5/a", &rules()).is_ok());
        let named = Rules { hosts: vec!["code.test".into()], proxied: true, ..rules() };
        assert!(place("https://code.test/a", &named).is_some());
        assert!(place("https://git.code.test/a", &named).is_some());
        assert!(place("https://evilcode.test/a", &named).is_none());
    }

    #[test]
    fn the_origin_inside_a_repository_is_held_to_the_same_rules() {
        brand::tenants::force(true);
        let base = tempfile::tempdir().expect("dir");
        let git = Git::at(base.path());
        git.text(&["init", "--quiet"]).expect("init");
        git.text(&["remote", "add", "origin", "https://1.1.1.1/a"]).expect("remote");
        assert!(route_of(&git).is_ok());
        git.text(&["config", "url.https://169.254.169.254/.insteadOf", "https://1.1.1.1/"]).expect("rewritten");
        assert!(route_of(&git).is_err());
        assert_eq!(lazily(base.path()), None);
        git.text(&["config", "--unset-all", "url.https://169.254.169.254/.insteadOf"]).expect("plain");
        assert!(route_of(&git).is_ok() && lazily(base.path()).is_some_and(|settings| !settings.is_empty()));
        for (key, value) in [
            ("remote.other.promisor", "true"),
            ("remote.https://169.254.169.254/x.partialCloneFilter", "blob:none"),
            ("extensions.partialClone", "https://169.254.169.254/x"),
            ("http.proxy", "http://169.254.169.254"),
            ("http.https://1.1.1.1/.proxy", "http://169.254.169.254"),
            ("remote.origin.proxy", "http://169.254.169.254"),
        ] {
            git.text(&["config", key, value]).expect("set");
            assert!(route_of(&git).is_err(), "{key}");
            git.text(&["config", "--unset-all", key]).expect("unset");
        }
        assert!(reaching(base.path()).is_ok() && pushing(base.path()).is_ok());
        git.text(&["config", "remote.origin.pushurl", "https://169.254.169.254/a"]).expect("pushed elsewhere");
        assert!(reaching(base.path()).is_ok() && pushing(base.path()).is_err());
        git.text(&["remote", "remove", "origin"]).expect("removed");
        assert!(route_of(&git).is_err(), "without an origin nothing is reached");
        assert!(checked("file:///etc").is_err() && route("/srv/a").is_err());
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
