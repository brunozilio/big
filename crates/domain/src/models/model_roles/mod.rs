use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::approval::PermissionMode;

mod feature;
mod purpose;
pub use feature::{BACKGROUND, FEATURES, Feature, FeatureSpec, purposes, role_key};
pub use purpose::Purpose;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModelRole(String);

impl ModelRole {
    pub fn named(name: &str) -> Self {
        Self(name.trim().to_ascii_lowercase())
    }

    pub fn name(&self) -> &str {
        &self.0
    }

    pub fn parse(text: &str) -> Option<Self> {
        Tiers::declared().role(text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierSpec {
    pub name: String,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub fallback: Option<String>,
    #[serde(default)]
    pub weight: Option<String>,
    #[serde(default)]
    pub session: bool,
    #[serde(default)]
    pub label: Option<TierLabel>,
    #[serde(default, deserialize_with = "purpose::words")]
    pub aliases: Option<Vec<String>>,
    #[serde(default, deserialize_with = "purpose::words")]
    pub purposes: Option<Vec<String>>,
    #[serde(default, deserialize_with = "purpose::words")]
    pub modes: Option<Vec<String>>,
    #[serde(default, deserialize_with = "purpose::words")]
    pub agents: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierLabel {
    #[serde(default)]
    pub en: String,
    #[serde(default)]
    pub es: String,
    #[serde(default)]
    pub pt: String,
}

impl TierSpec {
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.aliases.iter().flatten().map(String::as_str))
    }

    pub fn label_in(&self, language: crate::Language) -> String {
        let said = self.label.as_ref().map(|label| language.pick(&label.en, &label.es, &label.pt).trim().to_owned());
        said.filter(|text| !text.is_empty()).unwrap_or_else(|| self.name.clone())
    }
}

fn found<'a>(specs: &'a [TierSpec], name: &str) -> Option<&'a TierSpec> {
    let wanted = name.trim();
    let named = specs.iter().find(|spec| spec.name.eq_ignore_ascii_case(wanted));
    named.or_else(|| specs.iter().find(|spec| spec.names().any(|known| known.eq_ignore_ascii_case(wanted))))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tiers {
    listed: Vec<TierSpec>,
    inherited: Vec<TierSpec>,
}

static DECLARED: RwLock<Option<Arc<Tiers>>> = RwLock::new(None);

impl Tiers {
    pub fn read(value: &Value) -> Self {
        let listed = value.as_array().map(Vec::as_slice).unwrap_or_default();
        let mut kept: Vec<TierSpec> = Vec::new();
        for entry in listed {
            let Ok(mut spec) = serde_json::from_value::<TierSpec>(entry.clone()) else { continue };
            spec.name = spec.name.trim().to_ascii_lowercase();
            spec.fallback = spec.fallback.map(|next| next.trim().to_ascii_lowercase()).filter(|next| !next.is_empty());
            if spec.name.is_empty() || kept.iter().any(|known| known.name == spec.name) {
                continue;
            }
            kept.push(spec);
        }
        Self { listed: kept, inherited: Vec::new() }
    }

    pub fn assigned(&self) -> bool {
        self.listed.iter().any(TierSpec::assigned)
    }

    pub fn inheriting(mut self, layers: impl IntoIterator<Item = Tiers>) -> Self {
        for spec in layers.into_iter().filter(Tiers::assigned).flat_map(|layer| layer.listed) {
            if self.inherited.iter().all(|known| known.name != spec.name) {
                self.inherited.push(spec);
            }
        }
        self
    }

    pub fn all(&self) -> &[TierSpec] {
        &self.listed
    }

    pub fn find(&self, name: &str) -> Option<&TierSpec> {
        found(&self.listed, name)
    }

    pub fn known(&self, name: &str) -> Option<&TierSpec> {
        self.find(name).or_else(|| found(&self.inherited, name))
    }

    pub fn serving(&self, purpose: Purpose<'_>) -> Option<&TierSpec> {
        let named = |specs: &[TierSpec]| specs.iter().find(|spec| spec.serves(purpose)).map(|spec| spec.name.clone());
        let older = || named(&self.inherited).filter(|_| !self.assigned());
        named(&self.listed).or_else(older).and_then(|name| self.known(&name))
    }

    pub fn background(&self) -> Option<&TierSpec> {
        self.serving(Purpose::Background).filter(|spec| !spec.session)
    }

    pub fn own(&self, feature: Feature) -> Option<&TierSpec> {
        let group = self.background().map(|spec| spec.name.as_str());
        self.serving(Purpose::Feature(feature)).filter(|spec| group != Some(spec.name.as_str()))
    }

    pub fn for_feature(&self, feature: Feature) -> Option<&TierSpec> {
        if !feature.in_background() {
            return self.serving(Purpose::Feature(feature));
        }
        self.own(feature).or_else(|| self.background())
    }

    pub fn unknown_purposes(&self) -> Vec<(&str, &str)> {
        let known = |word: &str| purposes().any(|name| name.eq_ignore_ascii_case(word));
        let listed = self.listed.iter().flat_map(|spec| {
            spec.purposes.iter().flatten().map(|word| (spec.name.as_str(), word.as_str()))
        });
        listed.filter(|(_, word)| !known(word)).collect()
    }

    pub fn background_key(&self) -> String {
        self.background().map_or_else(|| role_key(BACKGROUND), |spec| spec.name.clone())
    }

    pub fn role_named(&self, text: &str) -> Option<String> {
        if let Some(spec) = self.known(text) {
            return (!spec.session).then(|| spec.name.clone());
        }
        match Feature::named(text) {
            Some(feature) => Some(role_key(feature.name())),
            None => text.trim().eq_ignore_ascii_case(BACKGROUND).then(|| self.background_key()),
        }
    }

    pub fn is_background(&self, name: &str) -> bool {
        self.background().is_some_and(|spec| self.known(name).is_some_and(|asked| asked.name == spec.name))
    }

    pub fn chain(&self, name: &str) -> Vec<&TierSpec> {
        let mut walked: Vec<&TierSpec> = Vec::new();
        let mut current = self.known(name);
        while let Some(spec) = current.filter(|spec| walked.iter().all(|seen| seen.name != spec.name)) {
            walked.push(spec);
            current = spec.fallback.as_deref().filter(|_| !spec.session).and_then(|next| self.known(next));
        }
        walked
    }

    pub fn weight(&self, tier: &str) -> Option<&str> {
        self.chain(tier)
            .into_iter()
            .find_map(|spec| spec.weight.as_deref().map(str::trim).filter(|weight| !weight.is_empty()))
    }

    pub fn roles(&self) -> impl Iterator<Item = &TierSpec> {
        self.listed.iter().filter(|spec| !spec.session)
    }

    pub fn role(&self, text: &str) -> Option<ModelRole> {
        self.find(text).filter(|spec| !spec.session).map(|spec| ModelRole::named(&spec.name))
    }

    pub fn declare(tiers: Arc<Tiers>) {
        *DECLARED.write().unwrap_or_else(PoisonError::into_inner) = Some(tiers);
    }

    pub fn declared() -> Arc<Tiers> {
        DECLARED.read().unwrap_or_else(PoisonError::into_inner).clone().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModelRoles(BTreeMap<ModelRole, String>);

impl ModelRoles {
    pub fn get(&self, role: &str) -> Option<&str> {
        self.0.get(&ModelRole::named(role)).map(String::as_str)
    }

    pub fn set(&mut self, role: &str, model: Option<String>) {
        let role = ModelRole::named(role);
        match model.map(|name| name.trim().to_owned()).filter(|name| !name.is_empty()) {
            Some(model) => self.0.insert(role, model),
            None => self.0.remove(&role),
        };
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(role, model)| (role.name(), model.as_str()))
    }

    pub fn settled(&self, tiers: &Tiers) -> Self {
        let mut settled = Self::default();
        for (role, model) in self.iter() {
            let name = tiers.known(role).map_or(role, |spec| spec.name.as_str());
            if name == role || self.get(name).is_none() {
                settled.set(name, Some(model.to_owned()));
            }
        }
        settled
    }

    fn first<'a>(&'a self, tiers: &Tiers, tier: &str, background: impl Fn() -> Option<&'a str>) -> Option<&'a str> {
        let chores = tiers.background().map(|spec| spec.name.as_str());
        tiers.chain(tier).into_iter().take_while(|spec| !spec.session).find_map(|spec| {
            if chores == Some(spec.name.as_str()) { background() } else { self.get(&spec.name) }
        })
    }

    pub fn for_turn<'a>(
        &'a self,
        tiers: &Tiers,
        session: &'a str,
        permission: PermissionMode,
        small: Option<&'a str>,
    ) -> &'a str {
        tiers
            .serving(Purpose::Mode(permission))
            .and_then(|spec| self.first(tiers, &spec.name, || small))
            .unwrap_or(session)
    }

    pub fn for_agent<'a>(&'a self, tiers: &Tiers, agent: &str, small: Option<&'a str>) -> Option<&'a str> {
        tiers.serving(Purpose::Agent(agent)).and_then(|spec| self.first(tiers, &spec.name, || small))
    }

    pub fn for_tier<'a>(&'a self, tiers: &Tiers, tier: &str, session: &'a str, small: Option<&'a str>) -> &'a str {
        let chores = || small.or_else(|| tiers.background().and_then(|spec| self.get(&spec.name)));
        self.first(tiers, tier, chores).unwrap_or(session)
    }

    pub fn chained(&self, tiers: &Tiers, tier: &str) -> Option<&str> {
        let chain = tiers.chain(tier);
        chain.into_iter().take_while(|spec| !spec.session).find_map(|spec| self.get(&spec.name))
    }

    pub fn for_background(&self, tiers: &Tiers) -> Option<&str> {
        match tiers.background() {
            Some(spec) => self.chained(tiers, &spec.name),
            None => self.get(&role_key(BACKGROUND)),
        }
    }

    pub fn feature(&self, feature: Feature) -> Option<&str> {
        self.get(&role_key(feature.name()))
    }
}

#[cfg(test)]
mod tests;
