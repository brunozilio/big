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
