use crate::descriptor::AuthSpec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    Institutional,
    Personal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonalAccounts {
    Allow,
    Deny,
}

impl PersonalAccounts {
    pub fn parse(value: &str) -> Self {
        match value.trim() {
            "allow" => Self::Allow,
            _ => Self::Deny,
        }
    }

    pub fn configured() -> Self {
        Self::parse(brand::connectors::PERSONAL_ACCOUNTS.get())
    }

    pub fn configured_for(shared: bool) -> Self {
        if shared { Self::parse(brand::connectors::SHARED_PERSONAL_ACCOUNTS.get()) } else { Self::configured() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Credential {
    Service,
    Person,
}

impl Credential {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "service" => Some(Self::Service),
            "person" => Some(Self::Person),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Service => "service",
            Self::Person => "person",
        }
    }

    pub fn of(auth: &AuthSpec, declared: Option<Credential>) -> Self {
        declared.unwrap_or(match auth {
            AuthSpec::Token(_) => Self::Service,
            AuthSpec::Device(_) | AuthSpec::Steps(_) | AuthSpec::Loopback(_) => Self::Person,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Held {
    pub credential: Credential,
    pub shared: bool,
}

impl Held {
    pub fn of(auth: &AuthSpec, declared: Option<Credential>, shared: bool) -> Self {
        Self { credential: Credential::of(auth, declared), shared }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInPolicy {
    allowed: Option<Vec<Credential>>,
    any: Vec<String>,
}

impl SignInPolicy {
    pub fn open() -> Self {
        Self { allowed: None, any: Vec::new() }
    }

    pub fn parse(allowed: &str, any: &str) -> Self {
        let words = |text: &str| -> Vec<String> {
            text.split([',', ' ']).map(str::trim).filter(|word| !word.is_empty()).map(str::to_owned).collect()
        };
        let allowed = words(allowed).iter().filter_map(|word| Credential::parse(word)).collect();
        Self { allowed: Some(allowed), any: words(any) }
    }

    pub fn shared() -> Self {
        Self::parse(brand::connectors::SHARED_SIGN_IN.get(), brand::connectors::SHARED_SIGN_IN_ANY.get())
    }

    pub fn configured_for(shared: bool) -> Self {
        if shared { Self::shared() } else { Self::open() }
    }

    pub fn allows(&self, provider: &str, credential: Credential) -> bool {
        match &self.allowed {
            None => true,
            Some(allowed) => allowed.contains(&credential) || self.any.iter().any(|key| key == provider),
        }
    }

    pub fn admits(&self, provider: &str, held: Held) -> bool {
        held.shared || self.allows(provider, held.credential)
    }
}

pub fn may_connect(policy: PersonalAccounts, holder: Holder) -> bool {
    match holder {
        Holder::Institutional => true,
        Holder::Personal => policy == PersonalAccounts::Allow,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flag_reads_allow_and_fails_closed_on_anything_else() {
        assert_eq!(PersonalAccounts::parse("allow"), PersonalAccounts::Allow);
        assert_eq!(PersonalAccounts::parse(" allow "), PersonalAccounts::Allow);
        assert_eq!(PersonalAccounts::parse("deny"), PersonalAccounts::Deny);
        assert_eq!(PersonalAccounts::parse(""), PersonalAccounts::Deny);
        assert_eq!(PersonalAccounts::parse("Allow"), PersonalAccounts::Deny);
    }

    #[test]
    fn institutional_connections_always_connect_and_personal_ones_follow_the_flag() {
        assert!(may_connect(PersonalAccounts::Deny, Holder::Institutional));
        assert!(may_connect(PersonalAccounts::Allow, Holder::Institutional));
        assert!(may_connect(PersonalAccounts::Allow, Holder::Personal));
        assert!(!may_connect(PersonalAccounts::Deny, Holder::Personal));
    }

    #[test]
    fn a_token_is_a_service_credential_unless_the_connector_says_otherwise() {
        let token = AuthSpec::Token(crate::descriptor::TokenSpec { fields: Vec::new(), form: Default::default() });
        assert_eq!(Credential::of(&token, None), Credential::Service);
        assert_eq!(Credential::of(&token, Some(Credential::Person)), Credential::Person);
        assert_eq!(Credential::parse("service"), Some(Credential::Service));
        assert_eq!(Credential::parse("bot"), None);
    }

    #[test]
    fn the_open_policy_allows_everything_and_a_listed_one_only_its_credentials_and_exceptions() {
        assert!(SignInPolicy::open().allows("any", Credential::Person));
        let policy = SignInPolicy::parse("service", "drawings");
        assert!(policy.allows("tickets", Credential::Service));
        assert!(!policy.allows("tickets", Credential::Person));
        assert!(policy.allows("drawings", Credential::Person));
        assert!(!SignInPolicy::parse("", "").allows("tickets", Credential::Service));
        let declared = Held { credential: Credential::Person, shared: true };
        assert!(SignInPolicy::parse("service", "").admits("tickets", declared));
        assert!(!SignInPolicy::parse("service", "").admits("tickets", Held { shared: false, ..declared }));
        assert!(policy.admits("drawings", Held { shared: false, ..declared }));
    }

    #[test]
    fn the_shipped_config_keeps_shared_mode_to_service_accounts() {
        let person = Held { credential: Credential::Person, shared: false };
        assert!(!SignInPolicy::shared().admits("any", person));
        assert!(SignInPolicy::shared().admits("any", Held { shared: true, ..person }));
        assert!(brand::connectors::SHARED_SIGN_IN_ANY.trim().is_empty());
        assert!(!SignInPolicy::shared().allows("tickets", Credential::Person));
        assert!(SignInPolicy::shared().allows("tickets", Credential::Service));
        assert_eq!(PersonalAccounts::configured_for(true), PersonalAccounts::Deny);
        assert_eq!(PersonalAccounts::configured_for(false), PersonalAccounts::configured());
    }

    #[test]
    fn the_shipped_config_allows_personal_accounts() {
        assert_eq!(PersonalAccounts::configured(), PersonalAccounts::Allow);
    }
}
