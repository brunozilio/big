use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ContextSlice {
    SystemPrompt,
    Tools,
    Mcp,
    Agents,
    Memory,
    Skills,
    Messages,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextShare {
    pub slice: ContextSlice,
    pub tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ContextUsage {
    pub used: u64,
    pub window: u64,
    pub reserved: u64,
    pub shares: Vec<ContextShare>,
}

pub fn percent_left(used: u64, window: Option<u64>) -> Option<u64> {
    let window = window.filter(|window| *window > 0)?;
    Some(100u64.saturating_sub(used.saturating_mul(100) / window))
}

impl ContextUsage {
    pub fn fraction(&self) -> f32 {
        if self.window == 0 { 0.0 } else { (self.used as f64 / self.window as f64).clamp(0.0, 1.0) as f32 }
    }

    pub fn percent(&self) -> u32 {
        (self.fraction() * 100.0).round() as u32
    }

    pub fn free(&self) -> u64 {
        self.window.saturating_sub(self.used).saturating_sub(self.reserved)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compaction {
    pub before: u64,
    pub after: u64,
    #[serde(default)]
    pub summary: String,
}

impl Compaction {
    pub fn freed(&self) -> u64 {
        self.before.saturating_sub(self.after)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SessionCommand {
    MeasureContext,
    Compact,
    Title,
    Suggest,
    Recap,
    Side,
    Rename,
    Rewind(u32),
    Branch(u32),
    Learn,
    Permissions,
    Answer,
}

impl SessionCommand {
    pub fn is_chore(self) -> bool {
        matches!(
            self,
            Self::Title
                | Self::Suggest
                | Self::Recap
                | Self::Side
                | Self::Rename
                | Self::Learn
                | Self::Permissions
                | Self::Answer
        )
    }

    pub fn stands_alone(self) -> bool {
        matches!(self, Self::Title | Self::Permissions | Self::Answer)
    }

    pub const fn feature(self) -> Option<crate::model_roles::Feature> {
        use crate::model_roles::Feature;
        match self {
            Self::Title => Some(Feature::Title),
            Self::Suggest => Some(Feature::Suggestion),
            Self::Recap => Some(Feature::Recap),
            Self::Side => Some(Feature::SideQuestion),
            Self::Learn => Some(Feature::Learning),
            Self::Permissions => Some(Feature::PermissionSuggestions),
            _ => None,
        }
    }

    pub const fn origin(self) -> crate::origin::Origin {
        use crate::origin::Origin;
        match self {
            Self::Title | Self::Rename => Origin::Title,
            Self::Recap | Self::Compact => Origin::Summary,
            Self::Permissions | Self::Learn => Origin::Review,
            _ => Origin::Step,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChoreAnswer {
    Title(String),
    Suggestion(String),
    Recap(String),
    Side(String),
    Learned(crate::learning::Proposal),
    Permissions(Vec<crate::permission::Suggested>),
    Answer(String),
}

pub fn compact_tokens(tokens: u64) -> String {
    let scaled = |value: f64, unit: &str| {
        let text = if value >= 100.0 { format!("{value:.0}") } else { format!("{value:.1}") };
        format!("{}{unit}", text.trim_end_matches(".0"))
    };
    match tokens {
        0..1_000 => tokens.to_string(),
        1_000..1_000_000 => scaled(tokens as f64 / 1_000.0, "k"),
        _ => scaled(tokens as f64 / 1_000_000.0, "m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_context_left_is_a_whole_percent_of_a_known_window() {
        assert_eq!(percent_left(50_000, Some(200_000)), Some(75));
        assert_eq!(percent_left(300_000, Some(200_000)), Some(0));
        assert_eq!(percent_left(1, Some(0)), None);
        assert_eq!(percent_left(1, None), None);
    }

    #[test]
    fn fraction_free_and_percent() {
        let usage = ContextUsage { used: 164_800, window: 1_000_000, reserved: 33_000, shares: vec![] };
        assert_eq!(usage.percent(), 16);
        assert_eq!(usage.free(), 802_200);
        assert_eq!(ContextUsage::default().fraction(), 0.0);
        let over = ContextUsage { used: 300_000, window: 200_000, reserved: 33_000, shares: vec![] };
        assert_eq!((over.fraction(), over.free()), (1.0, 0));
    }

    #[test]
    fn tokens_read_like_the_engine_prints_them() {
        assert_eq!(compact_tokens(435), "435");
        assert_eq!(compact_tokens(4_200), "4.2k");
        assert_eq!(compact_tokens(6_000), "6k");
        assert_eq!(compact_tokens(164_800), "165k");
        assert_eq!(compact_tokens(1_000_000), "1m");
    }

    #[test]
    fn a_chore_is_charged_to_what_it_does_and_the_rest_to_the_step() {
        use crate::origin::Origin;
        assert_eq!(SessionCommand::Title.origin(), Origin::Title);
        assert_eq!(SessionCommand::Recap.origin(), Origin::Summary);
        assert_eq!(SessionCommand::Compact.origin(), Origin::Summary);
        assert_eq!(SessionCommand::Permissions.origin(), Origin::Review);
        assert_eq!(SessionCommand::Side.origin(), Origin::Step);
    }

    #[test]
    fn compaction_reports_what_it_freed() {
        assert_eq!(Compaction { before: 19_875, after: 4_917, ..Compaction::default() }.freed(), 14_958);
        assert_eq!(Compaction { before: 10, after: 20, ..Compaction::default() }.freed(), 0);
    }
}
