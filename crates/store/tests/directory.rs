#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

#[macro_use]
mod common;

use common::Fresh;
use domain::principal::{Principal, UserId};
use domain::tenancy::GroupRole;

use store::Store;
use store::directory_pages::{Cursor, GroupsIn, Page, PeopleIn, Search, folded};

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

fn pages_follow_one_order_with_no_repeats_and_no_gaps_even_among_equal_names(fresh: Fresh) {
    let place = fresh();
    let store = place.open(0);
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

fn a_row_removed_or_added_between_pages_repeats_nothing_and_skips_nobody_else(fresh: Fresh) {
    let place = fresh();
    let store = place.open(0);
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

fn the_search_reads_names_and_logins_without_accents_or_case_and_takes_signs_literally(fresh: Fresh) {
    let place = fresh();
    let store = place.open(0);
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

fn members_groups_and_shares_are_paged_apart_from_who_is_left_to_pick(fresh: Fresh) {
    let place = fresh();
    let store = place.open(0);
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

fn what_was_written_before_is_found_and_ordered_once_the_store_opens_again(fresh: Fresh) {
    let place = fresh();
    let store = place.open(0);
    add(&store, "u-1", "Íris", "");
    add(&store, "u-2", "Ana", "");
    store.create_group("g", "Operações").expect("group");
    drop(store);
    place.raw("UPDATE users SET sort_key = '', search = ''", &[]);
    place.raw("UPDATE directory_groups SET sort_key = ''", &[]);
    let store = place.open(0);
    assert_eq!(people(&store, PeopleIn::Directory, "", 1), ["u-2", "u-1"]);
    assert_eq!(people(&store, PeopleIn::Directory, "iris", 1), ["u-1"]);
    assert_eq!(groups(&store, GroupsIn::Directory, "OPERACOES", 1), ["g"]);
}

fn a_person_is_rebuilt_renamed_marked_external_and_removed_with_its_memberships(fresh: Fresh) {
    let place = fresh();
    let store = place.open(0);
    add(&store, "u-1", "Ana", "");
    add(&store, "u-2", "Bia", "bia@example.com");
    let taken = Principal { user: UserId("u-3".into()), email: "bia@example.com".into(), name: "Outra".into() };
    assert!(!store.add_person(&taken, 1).expect("taken"));
    let signed_in = store.ensure_user(&taken, 2).expect("signed in");
    assert_eq!(signed_in.user.as_str(), "u-2", "who signs in is the entry of that e-mail");
    store.mark_external(&UserId("u-2".into())).expect("external");
    assert!(store.is_external(&UserId("u-2".into())).expect("read"));
    assert!(!store.is_external(&UserId("u-1".into())).expect("read"));
    let group = store.create_named_group("Loja").expect("group");
    store.set_member(&group, &UserId("u-2".into()), GroupRole::Member).expect("member");
    store.set_member(&group, &UserId("u-2".into()), GroupRole::Lead).expect("promoted");
    assert_eq!(store.memberships_of(&UserId("u-2".into())).expect("held")[0].role, GroupRole::Lead);
    store.remove_person(&UserId("u-2".into())).expect("removed");
    assert!(store.group_members(&group).expect("members").is_empty());
    assert_eq!(people(&store, PeopleIn::Directory, "", 9), ["u-1"]);
}

scenarios!(
    pages_follow_one_order_with_no_repeats_and_no_gaps_even_among_equal_names,
    a_row_removed_or_added_between_pages_repeats_nothing_and_skips_nobody_else,
    the_search_reads_names_and_logins_without_accents_or_case_and_takes_signs_literally,
    members_groups_and_shares_are_paged_apart_from_who_is_left_to_pick,
    what_was_written_before_is_found_and_ordered_once_the_store_opens_again,
    a_person_is_rebuilt_renamed_marked_external_and_removed_with_its_memberships,
);
