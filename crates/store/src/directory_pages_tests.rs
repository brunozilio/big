use domain::principal::{Principal, UserId};
use domain::tenancy::GroupRole;

use super::{Cursor, GroupsIn, Page, PeopleIn, Search, folded};
use crate::Store;

fn add(store: &Store, id: &str, name: &str, email: &str) {
    let person = Principal { user: UserId(id.into()), email: email.into(), name: name.into() };
    assert!(store.add_person(&person, 1).expect("person"));
}

fn all<T>(read: impl Fn(&Search) -> Page<T>, text: &str, limit: usize) -> Vec<T> {
    let mut search = Search { text: text.into(), after: None, limit };
    let mut found = Vec::new();
    loop {
        let page = read(&search);
        assert!(page.items.len() <= limit);
        found.extend(page.items);
        match page.next {
            Some(next) => search.after = Some(next),
            None => return found,
        }
    }
}

fn people(store: &Store, within: PeopleIn<'_>, text: &str, limit: usize) -> Vec<String> {
    let read = |search: &Search| store.people_page(within, search).expect("page");
    all(read, text, limit).into_iter().map(|entry| entry.principal.user.0).collect()
}

fn groups(store: &Store, within: GroupsIn<'_>, text: &str, limit: usize) -> Vec<String> {
    all(|search| store.groups_page(within, search).expect("page"), text, limit)
        .into_iter()
        .map(|group| group.id)
        .collect()
}

#[test]
fn pages_follow_one_order_with_no_repeats_and_no_gaps_even_among_equal_names() {
    let store = Store::in_memory(100).expect("store");
    for n in 0..53 {
        add(&store, &format!("u-{n:02}"), ["Ana", "ána", "Bia"][n % 3], "");
        store.create_group(&format!("g-{n:02}"), if n % 2 == 0 { "Loja" } else { "LOJA" }).expect("group");
    }
    let whole = people(&store, PeopleIn::Directory, "", 500);
    assert_eq!(whole.len(), 53);
    for limit in [1, 7, 53] {
        assert_eq!(people(&store, PeopleIn::Directory, "", limit), whole, "pages of {limit}");
    }
    assert_eq!(groups(&store, GroupsIn::Directory, "", 10), groups(&store, GroupsIn::Directory, "", 500));
    assert_eq!(groups(&store, GroupsIn::Directory, "", 10).len(), 53);
}

#[test]
fn a_row_removed_or_added_between_pages_repeats_nothing_and_skips_nobody_else() {
    let store = Store::in_memory(100).expect("store");
    for name in ["a", "b", "c", "d", "e"] {
        add(&store, &format!("u-{name}"), name, "");
    }
    let first = store.people_page(PeopleIn::Directory, &Search { limit: 2, ..Search::default() }).expect("first");
    assert_eq!(first.next, Some(Cursor { key: "b".into(), id: "u-b".into() }));
    store.remove_person(&UserId("u-b".into())).expect("the cursor's own row goes");
    add(&store, "u-a2", "a2", "");
    let rest = Search { after: first.next, limit: 50, ..Search::default() };
    let rest = store.people_page(PeopleIn::Directory, &rest).expect("rest");
    let ids: Vec<&str> = rest.items.iter().map(|entry| entry.principal.user.as_str()).collect();
    assert_eq!((ids, rest.next), (vec!["u-c", "u-d", "u-e"], None));
}

#[test]
fn the_search_reads_names_and_logins_without_accents_or_case_and_takes_signs_literally() {
    let store = Store::in_memory(100).expect("store");
    add(&store, "u-1", "José Conceição", "jose@example.com");
    add(&store, "u-2", "Bia", "bia_100%@example.com");
    add(&store, "u-3", "", "login.antigo");
    store.create_group("g", "Operações").expect("group");
    assert_eq!(folded("  ÇÃO ﬁ "), "cao fi");
    assert_eq!(people(&store, PeopleIn::Directory, "JOSE conceicao", 5), ["u-1"]);
    assert_eq!(people(&store, PeopleIn::Directory, "ANTIGO", 5), ["u-3"]);
    assert_eq!(people(&store, PeopleIn::Directory, "0%", 5), ["u-2"]);
    assert_eq!(people(&store, PeopleIn::Directory, "a_1", 5), ["u-2"]);
    assert!(people(&store, PeopleIn::Directory, "a%e", 5).is_empty());
    assert_eq!(groups(&store, GroupsIn::Directory, "operacoes", 5), ["g"]);
    store.edit_person(&UserId("u-1".into()), "Zé", "").expect("renamed");
    store.rename_group("g", "Suporte").expect("renamed");
    assert!(people(&store, PeopleIn::Directory, "jose", 5).is_empty());
    assert_eq!(people(&store, PeopleIn::Directory, "ze", 5), ["u-1"]);
    assert_eq!(groups(&store, GroupsIn::Directory, "suporte", 5), ["g"]);
}

#[test]
fn members_groups_and_shares_are_paged_apart_from_who_is_left_to_pick() {
    let store = Store::in_memory(100).expect("store");
    for name in ["ana", "bia", "caio"] {
        add(&store, name, name, "");
    }
    for name in ["a", "b", "c"] {
        store.create_group(name, name).expect("group");
    }
    store.set_member("a", &UserId("bia".into()), GroupRole::Lead).expect("member");
    store.grant("group:a", "group:c").expect("shared");
    let page = store.people_page(PeopleIn::Group("a"), &Search { limit: 5, ..Search::default() }).expect("members");
    assert_eq!(page.items[0].role, Some(GroupRole::Lead));
    assert_eq!(people(&store, PeopleIn::Group("a"), "", 1), ["bia"]);
    assert_eq!(people(&store, PeopleIn::OutOf("a"), "", 1), ["ana", "caio"]);
    assert_eq!(groups(&store, GroupsIn::Of("bia"), "", 1), ["a"]);
    assert_eq!(groups(&store, GroupsIn::Without("bia"), "", 1), ["b", "c"]);
    assert_eq!(groups(&store, GroupsIn::SharedBy("a"), "", 1), ["c"]);
    assert_eq!(groups(&store, GroupsIn::UnsharedBy("a"), "", 1), ["b"]);
}
