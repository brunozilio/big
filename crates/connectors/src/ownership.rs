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
        Self::parse(brand::connectors::PERSONAL_ACCOUNTS)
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
    fn the_shipped_config_allows_personal_accounts() {
        assert_eq!(PersonalAccounts::configured(), PersonalAccounts::Allow);
    }
}
