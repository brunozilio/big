use super::{GroupsIn, Asked, GROUP_TERMS, PeopleIn, groups_kept, people_asked, statement, terms_in};
use crate::Store;

fn plan(store: &Store, sql: &str, length: usize) -> String {
    let mut bound = database::args!["x", "", "", 50].to_vec();
    bound.extend([(1, "ana"), (4, "ana s")].iter().filter(|(least, _)| length >= *least).map(|(_, text)| {
        database::Value::Text((*text).to_owned())
    }));
    let rows = store.database().read(|conn| conn.query(&format!("EXPLAIN QUERY PLAN {sql}"), &bound)).expect("plan");
    rows.iter().map(|row| row.get::<String>(3).expect("detail")).collect::<Vec<_>>().join("\n")
}

#[test]
fn every_search_seeks_an_index_and_needs_no_sort() {
    let store = Store::in_memory(100).expect("store");
    for within in [PeopleIn::Directory, PeopleIn::OutOf("x")] {
        for length in [0, 3, 5] {
            let shown = plan(&store, &statement(&people_asked(within), length), length);
            assert!(!shown.contains("SCAN") && !shown.contains("TEMP B-TREE"), "{within:?} {length}: {shown}");
        }
    }
    for within in [GroupsIn::Directory, GroupsIn::Without("x"), GroupsIn::UnsharedBy("x")] {
        let (scope, kept) = groups_kept(within);
        let asked =
            Asked { terms: &GROUP_TERMS, columns: "d.id", joined: "", kept: &kept, scope: &scope, text: "sort_key" };
        let shown = plan(&store, &statement(&asked, 5), 5);
        assert!(shown.contains("SEARCH t USING"), "{within:?}: {shown}");
        assert!(!shown.contains("SCAN t") && !shown.contains("SCAN d"), "{within:?}: {shown}");
    }
    let members = plan(&store, &statement(&people_asked(PeopleIn::Group("x")), 0), 0);
    assert!(!members.contains("SCAN d"), "the members of a small group do not walk everyone: {members}");
}

#[test]
fn the_terms_are_every_run_of_up_to_three_letters_and_never_cross_the_name_and_the_login() {
    let terms = terms_in("ana\nb");
    assert_eq!(terms.into_iter().collect::<Vec<_>>(), ["a", "an", "ana", "b", "n", "na"]);
    assert!(terms_in("").is_empty());
}
