#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner<'a> {
    Nobody,
    Plugin(&'a str),
    Script(&'a str),
}

const BETWEEN: char = '\u{0}';

impl<'a> Owner<'a> {
    pub fn of(plugin: Option<&'a str>, script: &'a str) -> Self {
        plugin.map_or(Self::Script(script), Self::Plugin)
    }

    pub fn plugin(self) -> Option<&'a str> {
        match self {
            Self::Plugin(name) => Some(name),
            Self::Nobody | Self::Script(_) => None,
        }
    }

    pub fn installing(self, named: Option<&str>) -> Result<&'a str, String> {
        owned(self.plugin(), named)
    }

    pub fn prefix(self, session: &str) -> Result<String, String> {
        let (kind, name) = match self {
            Self::Plugin(name) => ("plugin", name),
            Self::Script(path) => ("script", path),
            Self::Nobody => return Err("a script the app does not know owns no processes".into()),
        };
        Ok(format!("{kind}{BETWEEN}{name}{BETWEEN}{session}{BETWEEN}"))
    }
}

pub fn owned<'a>(plugin: Option<&'a str>, named: Option<&str>) -> Result<&'a str, String> {
    let own = plugin.ok_or(
        "only a plugin owns installs: a tool names its plugin in spec.plugin and that plugin, from the same folder, \
         lists the tool in spec.tools",
    )?;
    match named {
        Some(named) if named != own => Err(format!("{own} reaches only its own installs, not those of {named}")),
        _ => Ok(own),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_are_the_caller_s_own_and_the_old_argument_may_only_repeat_it() {
        let plugin = Owner::of(Some("echoes"), "tools/Echoes.ts");
        assert_eq!(plugin.installing(None), Ok("echoes"));
        assert_eq!(plugin.installing(Some("echoes")), Ok("echoes"));
        assert!(plugin.installing(Some("other")).is_err_and(|why| why.contains("not those of other")));
        for other in [Owner::of(None, "tools/Echoes.ts"), Owner::Nobody] {
            assert!(other.installing(None).is_err() && other.installing(Some("echoes")).is_err(), "{other:?}");
        }
    }

    #[test]
    fn no_two_owners_or_sessions_share_a_prefix() {
        let owners = [Owner::Plugin("a"), Owner::Script("a"), Owner::Plugin("b")];
        let mut prefixes: Vec<String> =
            owners.iter().flat_map(|owner| ["", "s"].map(|session| owner.prefix(session))).flatten().collect();
        prefixes.sort();
        assert_eq!(prefixes.len(), 6);
        assert!(prefixes.windows(2).all(|pair| !pair[1].starts_with(&pair[0])), "{prefixes:?}");
        assert!(Owner::Nobody.prefix("s").is_err());
    }
}
