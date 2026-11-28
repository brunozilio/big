#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Owner {
    Org,
    Team(String),
    Service(String),
}

impl Owner {
    pub fn key(&self) -> String {
        match self {
            Self::Org => "org".to_owned(),
            Self::Team(team) => format!("team:{team}"),
            Self::Service(account) => format!("service:{account}"),
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        if key == "org" {
            return Some(Self::Org);
        }
        if let Some(account) = key.strip_prefix("service:").filter(|account| account.contains(':')) {
            return Some(Self::Service(account.to_owned()));
        }
        key.strip_prefix("team:").filter(|team| !team.is_empty()).map(|team| Self::Team(team.to_owned()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamRole {
    Lead,
    Member,
}

impl TeamRole {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "lead" => Some(Self::Lead),
            "member" => Some(Self::Member),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Lead => "lead",
            Self::Member => "member",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Membership {
    pub team: String,
    pub role: TeamRole,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Access {
    pub org_admin: bool,
    pub memberships: Vec<Membership>,
}

impl Access {
    pub fn can_use(&self, owner: &Owner) -> bool {
        match owner {
            Owner::Org => self.org_admin,
            Owner::Team(team) => self.memberships.iter().any(|held| held.team == *team),
            Owner::Service(_) => false,
        }
    }

    pub fn can_manage(&self, owner: &Owner) -> bool {
        match owner {
            Owner::Org => self.org_admin,
            Owner::Team(team) => {
                self.org_admin || self.memberships.iter().any(|held| held.team == *team && held.role == TeamRole::Lead)
            }
            Owner::Service(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member_of(team: &str) -> Membership {
        Membership { team: team.to_owned(), role: TeamRole::Member }
    }

    fn lead_of(team: &str) -> Membership {
        Membership { team: team.to_owned(), role: TeamRole::Lead }
    }

    #[test]
    fn owners_round_trip_through_their_key() {
        assert_eq!(Owner::parse(&Owner::Org.key()), Some(Owner::Org));
        assert_eq!(Owner::parse(&Owner::Team("a".into()).key()), Some(Owner::Team("a".into())));
        assert_eq!(Owner::parse("team:"), None);
        assert_eq!(Owner::parse("u-1"), None);
        assert_eq!(Owner::parse("service:workflow:entrega"), Some(Owner::Service("workflow:entrega".into())));
        assert_eq!(Owner::parse("service:"), None);
    }

    #[test]
    fn a_team_member_uses_only_its_own_team() {
        let access = Access { org_admin: false, memberships: vec![member_of("a")] };
        assert!(access.can_use(&Owner::Team("a".into())));
        assert!(!access.can_use(&Owner::Team("b".into())));
        assert!(!access.can_use(&Owner::Org));
    }

    #[test]
    fn belonging_to_the_organization_is_not_access_to_every_team() {
        let access = Access { org_admin: false, memberships: vec![lead_of("a")] };
        assert!(!access.can_use(&Owner::Team("b".into())));
        assert!(!access.can_manage(&Owner::Team("b".into())));
    }

    #[test]
    fn only_a_lead_manages_its_team_and_only_the_org_admin_manages_the_org() {
        let member = Access { org_admin: false, memberships: vec![member_of("a")] };
        let lead = Access { org_admin: false, memberships: vec![lead_of("a")] };
        let admin = Access { org_admin: true, memberships: vec![] };
        assert!(!member.can_manage(&Owner::Team("a".into())));
        assert!(lead.can_manage(&Owner::Team("a".into())));
        assert!(admin.can_manage(&Owner::Team("a".into())));
        assert!(!admin.can_use(&Owner::Team("a".into())));
        assert!(admin.can_manage(&Owner::Org));
        assert!(!lead.can_manage(&Owner::Org));
    }

    #[test]
    fn a_service_account_is_no_person_and_no_membership_gives_it_access() {
        let lead = Access { org_admin: false, memberships: vec![lead_of("a")] };
        let service = Owner::Service("workflow:entrega".into());
        assert!(!lead.can_use(&service));
        assert!(!lead.can_manage(&service));
    }

    #[test]
    fn the_team_role_parses_only_its_two_keys() {
        assert_eq!(TeamRole::parse("lead"), Some(TeamRole::Lead));
        assert_eq!(TeamRole::parse("member"), Some(TeamRole::Member));
        assert_eq!(TeamRole::parse("admin"), None);
        assert_eq!(TeamRole::Lead.key(), "lead");
    }
}
