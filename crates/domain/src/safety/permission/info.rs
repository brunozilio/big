#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PermissionsInfo {
    #[serde(default)]
    pub hooks: Vec<HookInfo>,
    #[serde(default)]
    pub interceptors: Vec<InterceptorInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HookInfo {
    pub event: crate::hooks::HookEvent,
    pub matcher: String,
    pub runs: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InterceptorInfo {
    pub kind: String,
    pub matcher: String,
    pub runs: String,
}
