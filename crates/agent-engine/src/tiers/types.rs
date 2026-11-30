pub const FILE: &str = "sdk/tiers.ts";

const SHAPE: &str = r#"
export type Words = string | string[];
export type Spoken = { en?: string; es?: string; pt?: string };
export type ModelTier = {
  name: string;
  about?: string;
  label?: Spoken;
  session?: boolean;
  fallback?: string;
  weight?: string;
  aliases?: Words;
  purposes?: TierPurpose | TierPurpose[];
  modes?: Words;
  agents?: Words;
};
"#;

pub fn types() -> String {
    let names: Vec<String> = domain::model_roles::purposes().map(|name| format!("  \"{name}\",\n")).collect();
    format!(
        "export const TIER_PURPOSES = [\n{}] as const;\n\nexport type TierPurpose = (typeof TIER_PURPOSES)[number];\n{SHAPE}",
        names.concat()
    )
}

#[cfg(test)]
mod tests {
    const UPDATE: &str = "UPDATE_SCHEMAS";

    #[test]
    fn the_published_types_are_the_purposes_of_the_app() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content").join(super::FILE);
        if std::env::var_os(UPDATE).is_some() {
            std::fs::write(path, super::types()).expect("the types");
            return;
        }
        let committed = std::fs::read_to_string(path).unwrap_or_default();
        assert!(
            committed == super::types(),
            "content/{} is not what the app reads now: run `cargo run -p xtask -- schemas`",
            super::FILE
        );
    }
}
