use domain::principal::{Principal, UserId};
use domain::tenancy::GroupRole;

use super::slug;
use crate::directory_pages::{GroupsIn, Search};
use crate::Store;

fn names_of(store: &Store) -> Vec<(String, String)> {
    let search = Search { limit: 99, ..Search::default() };
    let page = store.groups_page(GroupsIn::Directory, &search).expect("groups");
    page.items.into_iter().map(|group| (group.id, group.name)).collect()
}

fn person(id: &str, name: &str, email: &str) -> Principal {
    Principal { user: UserId(id.into()), email: email.into(), name: name.into() }
}

#[test]
fn a_member_keeps_one_role_per_group_and_leaves_it_cleanly() {
    let store = Store::in_memory(100).expect("store");
    let ana = UserId("ana".into());
    store.create_group("a", "Grupo A").expect("group");
    store.set_member("a", &ana, GroupRole::Member).expect("member");
    store.set_member("a", &ana, GroupRole::Lead).expect("promoted");
    let held = store.memberships_of(&ana).expect("memberships");
    assert_eq!(held.len(), 1);
    assert_eq!((held[0].group.as_str(), held[0].role), ("a", GroupRole::Lead));
    store.remove_member("a", &ana).expect("removed");
    assert!(store.memberships_of(&ana).expect("memberships").is_empty());
}

#[test]
fn groups_are_listed_once_each_and_creating_one_twice_changes_nothing() {
    let store = Store::in_memory(100).expect("store");
    store.create_group("b", "Grupo B").expect("group");
    store.create_group("b", "outro nome").expect("again");
    store.create_group("a", "Grupo A").expect("group");
    let names = names_of(&store);
    assert_eq!(names, vec![("a".to_owned(), "Grupo A".to_owned()), ("b".to_owned(), "Grupo B".to_owned())]);
}

#[test]
fn a_renamed_group_keeps_its_id_and_a_deleted_one_leaves_nothing_behind() {
    let store = Store::in_memory(100).expect("store");
    let ana = UserId("ana".into());
    store.create_group("a", "Grupo A").expect("group");
    store.create_group("b", "Grupo B").expect("group");
    store.set_member("a", &ana, GroupRole::Member).expect("member");
    store.grant("group:a", "group:b").expect("granted");
    store.grant("group:b", "group:a").expect("granted back");
    store.set_service_owner("service:workflow:default", "group:a").expect("owned");
    store.set_owner("connection", "board-a", "group:a").expect("connection owned");
    store.rename_group("a", "Outro nome").expect("renamed");
    assert!(names_of(&store).contains(&("a".to_owned(), "Outro nome".to_owned())));
    store.delete_group("a").expect("deleted");
    assert_eq!(names_of(&store), vec![("b".to_owned(), "Grupo B".to_owned())]);
    assert!(store.memberships_of(&ana).expect("memberships").is_empty());
    assert!(store.grants_from("group:b").expect("grants").is_empty());
    assert!(store.grantors_of("group:b").expect("grantors").is_empty());
    assert_eq!(store.service_owner("service:workflow:default").expect("owner"), Some("org".to_owned()));
    assert_eq!(store.owner_of("connection", "board-a").expect("owner"), "org");
}

#[test]
fn memberships_only_show_the_asked_user() {
    let store = Store::in_memory(100).expect("store");
    store.set_member("a", &UserId("ana".into()), GroupRole::Member).expect("ana");
    store.set_member("a", &UserId("bia".into()), GroupRole::Lead).expect("bia");
    assert_eq!(store.memberships_of(&UserId("bia".into())).expect("bia")[0].role, GroupRole::Lead);
    assert_eq!(store.memberships_of(&UserId("nobody".into())).expect("none").len(), 0);
}

#[test]
fn group_ids_come_from_the_name_and_never_repeat() {
    let store = Store::in_memory(100).expect("store");
    assert_eq!(slug("Pagamentos Ágeis"), "pagamentos-ageis");
    assert_eq!(slug("!!!"), "group");
    let first = store.create_named_group("Loja").expect("group");
    let second = store.create_named_group("Loja").expect("group");
    assert_eq!((first.as_str(), second.as_str()), ("loja", "loja-2"));
}

#[test]
fn people_without_email_are_entries_too_and_are_edited_and_removed_cleanly() {
    let store = Store::in_memory(100).expect("store");
    assert!(store.add_person(&person("u-1", "Ana", ""), 1).expect("ana"));
    assert!(store.add_person(&person("u-2", "Bia", ""), 1).expect("bia"));
    assert!(store.add_person(&person("u-3", "Caio", "caio@example.com"), 1).expect("caio"));
    assert!(!store.add_person(&person("u-4", "Outro", "caio@example.com"), 1).expect("taken"));
    assert!(!store.edit_person(&UserId("u-1".into()), "Ana Souza", "caio@example.com").expect("taken"));
    assert!(store.edit_person(&UserId("u-1".into()), "Ana Souza", "ana@example.com").expect("edited"));
    let ana = store.user(&UserId("u-1".into())).expect("read").expect("ana");
    assert_eq!((ana.name.as_str(), ana.email.as_str()), ("Ana Souza", "ana@example.com"));
    assert_eq!(store.user(&UserId("u-2".into())).expect("read").expect("bia").email, "");
    store.create_group("loja", "Loja").expect("group");
    store.set_member("loja", &UserId("u-2".into()), GroupRole::Member).expect("member");
    store.remove_person(&UserId("u-2".into())).expect("removed");
    assert!(store.user(&UserId("u-2".into())).expect("read").is_none());
    assert!(store.group_members("loja").expect("members").is_empty());
    let left = crate::directory_pages::Search { limit: 9, ..Default::default() };
    let left = store.people_page(crate::directory_pages::PeopleIn::Directory, &left).expect("people");
    assert_eq!(left.items.len(), 2);
    let ana = UserId("u-1".into());
    assert!(!store.person_entry(&ana, 1).expect("read").expect("ana").0.external);
    store.mark_external(&UserId("u-1".into())).expect("marked");
    assert!(store.person_entry(&ana, 1).expect("read").expect("ana").0.external);
}
