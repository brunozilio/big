use super::installed;

const MAKER_LOGO: &str = "<svg id=\"maker\"/>";
const OTHER_LOGO: &str = "<svg id=\"other\"/>";
const RESELLER_LOGO: &str = "<svg id=\"reseller\"/>";

const MAKER: &str = r#"export function provider() {
  return { id: "maker-sub", name: "Maker", rank: 210, owns: ["mk-"], makers: [["mk", "logo.svg"]],
    aliases: { large: "mk-large-2", small: "mk-small-2" }, smallModel: "mk-small-2" };
}"#;

const OTHER: &str = r#"export function provider() {
  return { id: "other-sub", name: "Other", rank: 211, owns: ["ot-", "q"], makers: [["ot", "mark.svg"], ["q", "mark.svg"]] };
}"#;

const RESELLER: &str =
    r#"export function provider() { return { id: "reseller-sub", name: "Reseller", rank: 212, logo: "logo.svg" }; }"#;

const OPEN: &str =
    r#"export function provider() { return { id: "open-sub", name: "Open", rank: 213, servesAll: true }; }"#;

fn install_all() {
    installed("maker", &[("index.ts", MAKER), ("logo.svg", MAKER_LOGO)]);
    installed("other", &[("index.ts", OTHER), ("mark.svg", OTHER_LOGO)]);
    installed("reseller", &[("index.ts", RESELLER), ("logo.svg", RESELLER_LOGO)]);
    installed("open", &[("index.ts", OPEN)]);
}

fn found(id: &'static str) -> &'static dyn crate::Provider {
    crate::providers::get(domain::ModelProvider::new(id)).unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn each_maker_declares_the_models_it_owns_and_a_reseller_serves_any_owned_one() {
    install_all();
    let owner = |model: &str| crate::owner(model).map(|found| found.id());
    assert_eq!(owner("mk-large-2"), Some("maker-sub"));
    assert_eq!(owner("reseller-sub:ot-fast"), Some("other-sub"));
    assert_eq!(owner("q3-mini"), Some("other-sub"));
    assert_eq!(owner("MK-Small-2"), Some("maker-sub"));
    assert_eq!(owner("nobody-1"), None);
    let maker = found("maker-sub");
    assert!(maker.serves("mk-small-2") && !maker.serves("ot-fast"));
    let reseller = found("reseller-sub");
    assert!(reseller.serves("mk-large") && reseller.serves("ot-fast") && reseller.serves("q4"));
    assert!(!reseller.serves("nobody-1"));
    assert!(found("open-sub").serves("anything"));
}

#[test]
fn short_names_and_the_small_model_are_what_each_provider_declares() {
    install_all();
    let maker = found("maker-sub");
    assert_eq!(maker.alias("large"), Some("mk-large-2"));
    assert_eq!(maker.alias("small"), Some("mk-small-2"));
    assert_eq!(maker.alias("other"), None);
    assert_eq!(found("reseller-sub").alias("small"), None);
    assert_eq!(maker.tier_model("background"), Some("mk-small-2"));
    assert_eq!(found("reseller-sub").tier_model("background"), None);
}

#[test]
fn the_logo_of_a_model_is_its_declared_maker_whatever_account_serves_it() {
    install_all();
    for (model, logo) in [
        ("mk-large-2", Some(MAKER_LOGO)),
        ("ot-fast", Some(OTHER_LOGO)),
        ("q3-mini", Some(OTHER_LOGO)),
        ("region.mk-large-2", Some(MAKER_LOGO)),
        ("auto-reseller", None),
    ] {
        assert_eq!(crate::maker(model), logo, "{model}");
    }
    let reseller = domain::ModelProvider::new("reseller-sub");
    assert_eq!(crate::logo("auto-reseller", reseller), RESELLER_LOGO);
    assert_eq!(crate::logo("region.mk-large-2", reseller), MAKER_LOGO);
}
