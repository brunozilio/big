use crate::model::Cache;

#[test]
fn a_declared_price_reaches_the_rates_of_a_provider_loaded_from_its_folder() {
    let root = std::env::temp_dir().join(format!("declared-prices-{}", uuid::Uuid::new_v4()));
    let folder = root.join("providers/cheap");
    std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("{error}"));
    let declared = r#"import { usd } from "sdk/providers/index.ts";
export function provider() {
  return { id: "cheap", name: "Cheap", laterDiscount: 0.5, searchPrice: 0.02, priceDate: "2026-01-02", basis: "api",
    prices: { "tiny-1": { ...usd(1, 2, 0.1, { short: 1.25, long: 2 }), laterDiscount: 0.75 } } };
}"#;
    std::fs::write(folder.join("index.ts"), declared).unwrap_or_else(|error| panic!("{error}"));
    let loaded = crate::scripted::ScriptedProvider::load_in(Some(&root), "providers/cheap/index.ts");
    let _ = std::fs::remove_dir_all(&root);
    let cheap = loaded.unwrap_or_else(|error| panic!("{error}"));
    let rates = crate::priced(&cheap, "cheap:tiny-1", crate::Asked::today(0, Cache::Long)).expect("priced");
    assert_eq!((rates.input, rates.output, rates.cache_write), (1_000_000, 2_000_000, 2_000_000));
    assert_eq!(crate::Provider::search_price(&cheap), Some(20_000));
    assert_eq!(crate::later_discount(&cheap, "tiny-1", crate::today()), Some(0.75));
    assert_eq!(crate::later_discount(&cheap, "other", crate::today()), Some(0.5));
    assert_eq!(crate::Provider::price_date(&cheap), "2026-01-02");
    assert_eq!(crate::Provider::basis(&cheap), domain::billing::Basis::Api);
    assert!(crate::priced(&cheap, "unreviewed-model", crate::Asked::today(0, Cache::Short)).is_none());
    let plain = super::fixture(
        "plain",
        &[("index.ts", r#"export function provider() { return { id: "plain", name: "Plain" }; }"#)],
    );
    assert_eq!(crate::Provider::search_price(&plain), None);
    assert_eq!(crate::later_discount(&plain, "tiny-1", crate::today()), None);
}

#[test]
fn a_provider_made_for_a_newer_sdk_says_which_name_is_missing_from_which_module() {
    let root = std::env::temp_dir().join(format!("newer-sdk-{}", uuid::Uuid::new_v4()));
    let folder = root.join("providers/newer");
    std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("{error}"));
    let prices = r#"import { usd, tomorrow } from "sdk/providers/index.ts";
export const PRICES = { "m": tomorrow(usd(1, 2, 0, 0)) };"#;
    let declared = r#"import { PRICES } from "./prices.ts";
export function provider() { return { id: "newer", name: "Newer", prices: PRICES }; }"#;
    for (path, text) in [("prices.ts", prices), ("index.ts", declared)] {
        std::fs::write(folder.join(path), text).unwrap_or_else(|error| panic!("{error}"));
    }
    let loaded = crate::scripted::ScriptedProvider::load_in(Some(&root), "providers/newer/index.ts");
    let _ = std::fs::remove_dir_all(&root);
    let said = loaded.err().map(|error| error.to_string()).unwrap_or_default();
    assert!(said.contains("Could not find export 'tomorrow' in module 'sdk/providers/index.ts'"), "{said}");
}

#[test]
fn the_sdk_declares_the_search_unit_and_the_prices_of_a_modality() {
    let declared = r#"import { modal, searched, usd } from "sdk/providers/index.ts";
export function provider() {
  return { id: "heard", name: "Heard", prices: {
    "m": searched(0.035, modal("audio", { input: 1 }, usd(0.3, 2.5, 0.03, 0)), "prompt"),
    "n": searched(0.014, usd(1, 2, 0.1, 0)) } };
}"#;
    let heard = super::fixture("heard", &[("index.ts", declared)]);
    let cost = |model: &str| crate::search_price(&heard, "", model, crate::today()).map(|price| price.cost(2));
    assert_eq!((cost("m"), cost("n")), (Some(0.035), Some(0.028)));
    let asked = crate::Asked::today(0, Cache::Short);
    let audio = crate::priced_modality(&heard, "", ("heard:m", "audio"), asked).expect("priced");
    assert_eq!((audio.input, audio.output, audio.cache_read), (1_000_000, 2_500_000, 30_000));
    assert_eq!(crate::priced_modality(&heard, "", ("heard:n", "audio"), asked), None);
}
