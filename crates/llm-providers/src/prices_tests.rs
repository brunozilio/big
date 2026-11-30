use super::*;

fn declared(json: serde_json::Value) -> Prices {
    serde_json::from_value(json).unwrap_or_else(|error| panic!("{error}"))
}

fn day(text: &str) -> Day {
    text.parse().unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn a_dated_price_takes_over_on_its_day_and_the_latest_one_due_is_used() {
    let prices = declared(serde_json::json!({
        "m": [
            { "input": 1, "output": 5, "cacheRead": 0.1, "cacheWrite": 0, "search": 0.014 },
            { "from": "2027-01-01", "input": 4, "output": 20, "cacheRead": 0.4, "cacheWrite": 0 },
            { "from": "2026-12-01", "input": 2, "output": 10, "cacheRead": 0.2, "cacheWrite": 0 },
        ],
        "later": [{ "from": "2026-12-01", "input": 3, "output": 3, "cacheRead": 0, "cacheWrite": 0 }],
    }));
    let input = |model: &str, on: &str| prices.rates(model, 0, Cache::Short, day(on)).map(|rates| rates.input);
    assert_eq!(input("m", "2026-11-30"), Some(1_000_000));
    assert_eq!(input("m", "2026-12-01"), Some(2_000_000));
    assert_eq!(input("m", "2026-12-31"), Some(2_000_000));
    assert_eq!(input("m", "2027-01-01"), Some(4_000_000));
    assert_eq!(input("later", "2026-11-30"), None, "a model priced only from a later day is not priced before it");
    assert_eq!(input("later", "2026-12-01"), Some(3_000_000));
    assert_eq!(prices.search("m", day("2026-11-30")), Some(SearchPrice { micro: 14_000, per: SearchUnit::Query }));
    assert_eq!(prices.search("m", day("2026-12-01")), None, "each dated price declares its own search charge");
    let wrong: Result<Prices, _> =
        serde_json::from_value(serde_json::json!({ "m": [{ "from": "December", "input": 1, "output": 1, "cacheRead": 0, "cacheWrite": 0 }] }));
    assert!(wrong.is_err(), "a day that is not YYYY-MM-DD is refused");
}

#[test]
fn a_search_is_charged_per_query_or_once_per_prompt_as_the_price_declares() {
    let prices = declared(serde_json::json!({
        "query": { "input": 1, "output": 1, "cacheRead": 0, "cacheWrite": 0, "search": 0.014 },
        "prompt": { "input": 1, "output": 1, "cacheRead": 0, "cacheWrite": 0, "search": 0.035, "searchPer": "prompt" },
    }));
    let cost = |model: &str, searches| prices.search(model, day("2026-11-30")).map(|price| price.cost(searches));
    assert_eq!((cost("query", 0), cost("query", 3)), (Some(0.0), Some(0.042)));
    assert_eq!((cost("prompt", 0), cost("prompt", 1), cost("prompt", 3)), (Some(0.0), Some(0.035), Some(0.035)));
    let wrong: Result<Prices, _> = serde_json::from_value(serde_json::json!({
        "m": { "input": 1, "output": 1, "cacheRead": 0, "cacheWrite": 0, "search": 1, "searchPer": "hour" },
    }));
    assert!(wrong.is_err(), "an unknown unit is refused instead of charged as another one");
}

#[test]
fn a_modality_takes_its_own_prices_and_the_text_ones_where_it_declares_none() {
    let prices = declared(serde_json::json!({
        "m": { "input": 0.25, "output": 1.5, "cacheRead": 0.025, "cacheWrite": 0,
            "modalities": { "Audio": { "input": 0.5, "cacheRead": 0.05 } },
            "tiers": [{ "above": 1_000, "input": 1, "output": 2, "cacheRead": 0.1, "cacheWrite": 0,
                "modalities": { "audio": { "input": 4 } } }] },
    }));
    let rates = |modality: &str, prompt| prices.modality("m", modality, (prompt, Cache::Short), day("2026-11-30"));
    let audio = rates("audio", 1_000).map(|rates| (rates.input, rates.output, rates.cache_read));
    assert_eq!(audio, Some((500_000, 1_500_000, 50_000)));
    assert_eq!(rates("audio", 1_001).map(|rates| (rates.input, rates.cache_read)), Some((4_000_000, 100_000)));
    assert_eq!(rates("image", 0), None, "a modality without prices is charged as text");
    assert_eq!(prices.modality("other", "audio", (0, Cache::Short), day("2026-11-30")), None);
}

#[test]
fn a_line_is_usd_per_million_and_a_later_tier_takes_over_above_its_size() {
    let line = "0.1 0.5 0.01 0.125 | 100000 0.5 2.5 0.05 0.625";
    let input = |tokens| tier(line, tokens).map(|rates| rates.input);
    assert_eq!(input(100_000), Some(100_000));
    assert_eq!(input(100_001), Some(500_000));
    assert_eq!(
        tier("4 20 0.4 5", 0),
        Some(TokenRates { input: 4_000_000, output: 20_000_000, cache_read: 400_000, cache_write: 5_000_000 })
    );
    assert_eq!(tier("4 20", 0), None);
    assert_eq!(tier("x 1 1 1", 0), None);
}

#[test]
fn model_and_provider_names_match_their_config_keys() {
    assert_eq!(key("pilot:acme-sonnet-4.5"), "acme_sonnet_4_5");
    assert_eq!(key("relay-sub"), "relay_sub");
}

#[test]
fn a_declared_price_is_found_by_any_spelling_of_the_model_and_tiers_by_prompt_size() {
    let prices = declared(serde_json::json!({
        "acme-haiku-5.5": { "input": 0.1, "output": 0.5, "cacheRead": 0.01, "cacheWrite": 0.125,
            "tiers": [{ "above": 100_000, "input": 0.5, "output": 2.5, "cacheRead": 0.05, "cacheWrite": 0.625 }] },
    }));
    let on = day("2026-01-01");
    let input = |model: &str, tokens| prices.rates(model, tokens, Cache::Short, on).map(|rates| rates.input);
    assert_eq!(input("acme-haiku-5-5", 100_000), Some(100_000));
    assert_eq!(input("reseller:acme-haiku-5.5", 100_001), Some(500_000));
    assert_eq!(input("region.acme-haiku-5.5", 0), None, "a name the provider dresses up is its own to undress");
    assert_eq!(input("acme-haiku-4-5", 0), None);
    assert!(NONE.rates("acme-haiku-5-5", 0, Cache::Short, on).is_none());
}

#[test]
fn the_cache_write_can_be_priced_per_lifetime() {
    let prices = declared(serde_json::json!({
        "m": { "input": 1, "output": 2, "cacheRead": 0.1, "cacheWrite": { "short": 1.25, "long": 2 } },
        "flat": { "input": 1, "output": 2, "cacheRead": 0.1, "cacheWrite": 1.25, "laterDiscount": 0.25 },
    }));
    let write = |model: &str, cache| prices.rates(model, 0, cache, day("2026-01-01")).map(|rates| rates.cache_write);
    assert_eq!(write("m", Cache::Long), Some(2_000_000));
    assert_eq!(write("m", Cache::Short), Some(1_250_000));
    assert_eq!(write("m", Cache::None), Some(1_250_000), "an unlisted lifetime takes the short one");
    assert_eq!(write("flat", Cache::Long), Some(1_250_000));
    let of = |model: &str, lifetime: &str| prices.cache_write(model, lifetime, 0, day("2026-01-01"));
    assert_eq!((of("m", "long"), of("m", "short")), (Some(2_000_000), Some(1_250_000)));
    assert_eq!((of("m", "12h"), of("flat", "long"), of("none", "long")), (None, None, None));
    assert_eq!(prices.price("flat", day("2026-01-01")).and_then(|price| price.later_discount), Some(0.25));
}

#[test]
fn without_an_override_in_the_config_nothing_is_overridden() {
    assert!(overridden("acme-sub", "acme-opus-5-5", 0).is_none());
}
