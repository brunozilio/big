use std::path::Path;

use super::super::{ENTRY, FOLDER, ScriptedProvider};
use crate::config::Configuration;
use crate::provider::Provider;

const NEWCOMER: &str = r#"import { looks, object, read } from "sdk/connectors/contracts.ts";
export const config = {
  title: { required: true, description: "The name shown for the connector" },
  pages: { type: "integer", default: 20 },
  tags: { type: "list" },
};
export function provider(_args, ctx) {
  const name = `${ctx.config.title} ${ctx.config.pages + 1} ${(ctx.config.tags ?? []).join("+")}`;
  return { schema_version: 2, name, capabilities: ["notes"], auth: { kind: "token", fields: [] },
    actions: [read("notes.list", object([]), object([]), looks())] };
}
export function call() { return null; }
"#;

const UNDECLARED: &str = r#"import { looks, object, read } from "sdk/connectors/contracts.ts";
export function provider(_args, ctx) {
  return { schema_version: 2, name: `${ctx.config.title ?? "none"} ${typeof ctx.config.pages}`, capabilities: ["notes"],
    auth: { kind: "token", fields: [] }, actions: [read("notes.list", object([]), object([]), looks())] };
}
export function call() { return null; }
"#;

fn written(root: &Path, name: &str, source: &str) -> String {
    let dir = root.join(FOLDER).join(name);
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join(ENTRY), source).expect("index");
    format!("{FOLDER}{name}/{ENTRY}")
}

fn configuration(root: &Path, text: &str) -> Configuration {
    let file = root.join(crate::config::FILE);
    std::fs::write(&file, text).expect("config.toml");
    Configuration::built().with_file(&file)
}

fn named(root: &Path, entry: &str, configuration: &Configuration) -> Result<String, String> {
    ScriptedProvider::load_with(Some(root), entry, configuration).map(|provider| provider.descriptor().name)
}

#[test]
fn a_new_connector_reads_its_section_of_the_config_file_without_a_build() {
    let root = tempfile::tempdir().expect("root");
    let entry = written(root.path(), "newcomer", NEWCOMER);
    let read = configuration(root.path(), "[connectors.newcomer]\ntitle = \"Notes\"\ntags = \"a b\"\n");
    assert_eq!(named(root.path(), &entry, &read), Ok("Notes 21 a+b".to_owned()));
    let changed = configuration(root.path(), "[connectors.newcomer]\ntitle = \"Pad\"\npages = 4\n");
    assert_eq!(named(root.path(), &entry, &changed), Ok("Pad 5 ".to_owned()));
}

#[test]
fn a_connector_without_a_schema_keeps_reading_its_section_as_text() {
    let root = tempfile::tempdir().expect("root");
    let entry = written(root.path(), "undeclared", UNDECLARED);
    let read = configuration(root.path(), "[connectors.undeclared]\ntitle = \"Plain\"\npages = 4\n");
    assert_eq!(named(root.path(), &entry, &read), Ok("Plain string".to_owned()));
    assert_eq!(named(root.path(), &entry, &Configuration::built()), Ok("none undefined".to_owned()));
}

#[test]
fn a_section_that_breaks_the_schema_fails_only_its_connector() {
    let root = tempfile::tempdir().expect("root");
    let broken = written(root.path(), "newcomer", NEWCOMER);
    let fine = written(root.path(), "undeclared", UNDECLARED);
    let read = configuration(
        root.path(),
        "[connectors.newcomer]\npages = \"many\"\n\n[connectors.undeclared]\ntitle = \"Still\"\n",
    );
    let refused = named(root.path(), &broken, &read).err().unwrap_or_default();
    assert!(refused.contains("the [connectors.newcomer] section of config.toml"), "{refused}");
    assert!(refused.contains("`title` is required") && refused.contains("`pages` must be a whole number"), "{refused}");
    assert_eq!(named(root.path(), &fine, &read), Ok("Still undefined".to_owned()));
}

#[test]
fn every_shipped_connector_s_section_meets_the_schema_it_declares() {
    for entry in super::super::entries() {
        ScriptedProvider::load_with(None, &entry, &Configuration::built())
            .unwrap_or_else(|error| panic!("{entry}: {error}"));
    }
}

#[test]
fn no_shipped_connector_takes_a_section_of_the_platform_config() {
    let built = Configuration::built();
    for entry in super::super::entries() {
        let named = entry.rsplit('/').nth(1).unwrap_or_default();
        assert!(built.connector(named).is_empty(), "{entry}: the defaults belong in the connector's config export");
    }
}

const DEFAULTS: &str = r#"import { looks, object, read } from "sdk/connectors/contracts.ts";
export const config = { host: { required: true, default: "notes.example", description: "The host" } };
export function provider(_args, ctx) {
  return { schema_version: 2, name: ctx.config.host, capabilities: ["notes"], auth: { kind: "token", fields: [] },
    actions: [read("notes.list", object([]), object([]), looks())] };
}
export function call() { return null; }
"#;

#[test]
fn a_connector_takes_its_declared_defaults_and_the_config_file_still_overrides_them() {
    let root = tempfile::tempdir().expect("root");
    let entry = written(root.path(), "defaulted", DEFAULTS);
    assert_eq!(named(root.path(), &entry, &Configuration::built()), Ok("notes.example".to_owned()));
    let changed = configuration(root.path(), "[connectors.defaulted]\nhost = \"notes.test\"\n");
    assert_eq!(named(root.path(), &entry, &changed), Ok("notes.test".to_owned()));
}

const SEES: &str = r#"import { looks, object, read } from "sdk/connectors/contracts.ts";
export function provider(_args, ctx) {
  const keys = Object.keys(ctx.config).sort().map((key) => `${key}=${ctx.config[key]}`).join(" ");
  const shared = Object.keys(ctx.connectors).filter((key) => key.includes(".") || key === "title").length;
  return { schema_version: 2, name: `${keys}|${shared}`, capabilities: ["notes"], auth: { kind: "token", fields: [] },
    actions: [read("notes.list", object([]), object([]), looks())] };
}
export function call() { return null; }
"#;

#[test]
fn the_connector_s_subtable_sits_beside_the_platform_keys_without_reaching_them() {
    let root = tempfile::tempdir().expect("root");
    let entry = written(root.path(), "seer", SEES);
    let read = configuration(root.path(), "[connectors]\nmarker = \"own\"\n\n[connectors.seer]\ntitle = \"Mine\"\n");
    assert_eq!(named(root.path(), &entry, &read), Ok("title=Mine|0".to_owned()));
    assert_eq!(read.section("connectors")["marker"], "own");
    assert!(!read.section("connectors").contains_key("title"));
    let quoted = configuration(root.path(), "[ connectors . \"seer\" ]\ntitle = \"Quoted\"\n");
    assert_eq!(named(root.path(), &entry, &quoted), Ok("title=Quoted|0".to_owned()));
}

#[test]
fn a_former_top_level_section_still_reaches_its_connector_and_the_subtable_wins() {
    let root = tempfile::tempdir().expect("root");
    let entry = written(root.path(), "seer", SEES);
    let former = configuration(root.path(), "[seer]\ntitle = \"Old\"\npages = 2\n");
    assert_eq!(named(root.path(), &entry, &former), Ok("pages=2 title=Old|0".to_owned()));
    let both = configuration(root.path(), "[seer]\ntitle = \"Old\"\npages = 2\n\n[connectors.seer]\ntitle = \"New\"\n");
    assert_eq!(named(root.path(), &entry, &both), Ok("pages=2 title=New|0".to_owned()));
}

#[test]
fn a_connector_named_like_a_platform_section_never_takes_that_section() {
    let root = tempfile::tempdir().expect("root");
    let platform = ["audit", "server", "web", "connectors"].into_iter().find(|name| crate::config::platform(name));
    let platform = platform.expect("a platform section");
    let entry = written(root.path(), platform, SEES);
    assert_eq!(named(root.path(), &entry, &Configuration::built()), Ok("|0".to_owned()));
    let text = format!("[{platform}]\nextra = \"x\"\n\n[connectors.{platform}]\ntitle = \"Own\"\n");
    assert_eq!(named(root.path(), &entry, &configuration(root.path(), &text)), Ok("title=Own|0".to_owned()));
}
