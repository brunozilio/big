use serde::{Deserialize, Serialize};

use crate::Language;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Feature {
    Title,
    Suggestion,
    Recap,
    SideQuestion,
    Learning,
    PermissionSuggestions,
    PermissionReview,
    FollowThrough,
    Reading,
    ScriptAdaptation,
    DeviceTools,
    Stuck,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeatureSpec {
    pub feature: Feature,
    pub name: &'static str,
    pub label: [&'static str; 3],
}

const fn spec(feature: Feature, name: &'static str, label: [&'static str; 3]) -> FeatureSpec {
    FeatureSpec { feature, name, label }
}

pub const BACKGROUND: &str = "background";

pub const FEATURES: [FeatureSpec; 12] = [
    spec(Feature::Title, "title", ["Titles", "Títulos", "Títulos"]),
    spec(Feature::Suggestion, "suggestion", ["Suggested message", "Mensaje sugerido", "Mensagem sugerida"]),
    spec(Feature::Recap, "recap", ["Summaries", "Resúmenes", "Resumos"]),
    spec(Feature::SideQuestion, "side-question", ["Side questions", "Preguntas aparte", "Perguntas à parte"]),
    spec(Feature::Learning, "learning", ["Lessons", "Lecciones", "Lições"]),
    spec(
        Feature::PermissionSuggestions,
        "permission-suggestions",
        ["Permission suggestions", "Sugerencias de permiso", "Sugestões de permissão"],
    ),
    spec(
        Feature::PermissionReview,
        "permission-review",
        ["Permission review", "Revisión de permisos", "Revisão de permissões"],
    ),
    spec(Feature::FollowThrough, "follow-through", ["Follow-through check", "Control de cierre", "Conferência do fim"]),
    spec(Feature::Reading, "reading", ["Page reading", "Lectura de páginas", "Leitura de páginas"]),
    spec(
        Feature::ScriptAdaptation,
        "script-adaptation",
        ["Script adaptation", "Adaptación de scripts", "Adaptação de scripts"],
    ),
    spec(
        Feature::DeviceTools,
        "device-tools",
        ["Device tools", "Herramientas de dispositivo", "Ferramentas de dispositivo"],
    ),
    spec(Feature::Stuck, "stuck", ["Stuck agent", "Agente atascado", "Agente travado"]),
];

pub fn purposes() -> impl Iterator<Item = &'static str> {
    std::iter::once(BACKGROUND).chain(FEATURES.iter().map(|listed| listed.name))
}

impl Feature {
    pub fn name(self) -> &'static str {
        FEATURES.iter().find(|listed| listed.feature == self).map_or(BACKGROUND, |listed| listed.name)
    }

    pub fn in_background(self) -> bool {
        self != Self::Stuck
    }

    pub fn named(word: &str) -> Option<Self> {
        let wanted = word.trim();
        FEATURES.iter().find(|listed| listed.name.eq_ignore_ascii_case(wanted)).map(|listed| listed.feature)
    }
}

impl FeatureSpec {
    pub fn label_in(&self, language: Language) -> &'static str {
        let [english, spanish, portuguese] = self.label;
        language.pick(english, spanish, portuguese)
    }
}

pub fn role_key(purpose: &str) -> String {
    format!("purpose:{purpose}")
}
