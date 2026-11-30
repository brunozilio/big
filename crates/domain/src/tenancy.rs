pub const GROUP_PREFIX: &str = "group:";
const FORMER_GROUP_PREFIX: &str = "team:";

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Owner {
    Org,
    Group(String),
    Service(String),
}

impl Owner {
    pub fn key(&self) -> String {
        match self {
            Self::Org => "org".to_owned(),
            Self::Group(group) => format!("{GROUP_PREFIX}{group}"),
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
        key.strip_prefix(GROUP_PREFIX)
            .or_else(|| key.strip_prefix(FORMER_GROUP_PREFIX))
            .filter(|group| !group.is_empty())
            .map(|group| Self::Group(group.to_owned()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupRole {
    Lead,
    Member,
}

impl GroupRole {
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
    pub group: String,
    pub role: GroupRole,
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
            Owner::Group(group) => self.memberships.iter().any(|held| held.group == *group),
            Owner::Service(_) => false,
        }
    }

    pub fn can_manage(&self, owner: &Owner) -> bool {
        match owner {
            Owner::Org => self.org_admin,
            Owner::Group(group) => {
                self.org_admin || self.memberships.iter().any(|held| held.group == *group && held.role == GroupRole::Lead)
            }
            Owner::Service(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member_of(group: &str) -> Membership {
        Membership { group: group.to_owned(), role: GroupRole::Member }
    }

    fn lead_of(group: &str) -> Membership {
        Membership { group: group.to_owned(), role: GroupRole::Lead }
    }

    #[test]
    fn owners_round_trip_through_their_key() {
        assert_eq!(Owner::parse(&Owner::Org.key()), Some(Owner::Org));
        assert_eq!(Owner::parse(&Owner::Group("a".into()).key()), Some(Owner::Group("a".into())));
        assert_eq!(Owner::parse("group:"), None);
        assert_eq!(Owner::parse("u-1"), None);
        assert_eq!(Owner::parse("team:a"), Some(Owner::Group("a".into())), "keys written before groups still read");
        assert_eq!(Owner::parse("service:workflow:entrega"), Some(Owner::Service("workflow:entrega".into())));
        assert_eq!(Owner::parse("service:"), None);
    }

    #[test]
    fn a_group_member_uses_only_its_own_group() {
        let access = Access { org_admin: false, memberships: vec![member_of("a")] };
        assert!(access.can_use(&Owner::Group("a".into())));
        assert!(!access.can_use(&Owner::Group("b".into())));
        assert!(!access.can_use(&Owner::Org));
    }

    #[test]
    fn belonging_to_the_organization_is_not_access_to_every_group() {
        let access = Access { org_admin: false, memberships: vec![lead_of("a")] };
        assert!(!access.can_use(&Owner::Group("b".into())));
        assert!(!access.can_manage(&Owner::Group("b".into())));
    }

    #[test]
    fn only_a_lead_manages_its_group_and_only_the_org_admin_manages_the_org() {
        let member = Access { org_admin: false, memberships: vec![member_of("a")] };
        let lead = Access { org_admin: false, memberships: vec![lead_of("a")] };
        let admin = Access { org_admin: true, memberships: vec![] };
        assert!(!member.can_manage(&Owner::Group("a".into())));
        assert!(lead.can_manage(&Owner::Group("a".into())));
        assert!(admin.can_manage(&Owner::Group("a".into())));
        assert!(!admin.can_use(&Owner::Group("a".into())));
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
    fn the_group_role_parses_only_its_two_keys() {
        assert_eq!(GroupRole::parse("lead"), Some(GroupRole::Lead));
        assert_eq!(GroupRole::parse("member"), Some(GroupRole::Member));
        assert_eq!(GroupRole::parse("admin"), None);
        assert_eq!(GroupRole::Lead.key(), "lead");
    }
}
