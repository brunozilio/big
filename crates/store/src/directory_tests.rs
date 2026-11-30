use domain::principal::{Principal, UserId};
use domain::tenancy::TeamRole;

use super::{Placed, slug};
use crate::Store;

fn person(id: &str, name: &str, email: &str) -> Principal {
    Principal { user: UserId(id.into()), email: email.into(), name: name.into() }
}

fn teams_of(store: &Store, user: &UserId) -> Vec<String> {
    store.memberships_of(user).expect("memberships").into_iter().map(|held| held.team).collect()
}

#[test]
fn a_person_in_a_nested_area_counts_in_every_area_above_it() {
    let store = Store::in_memory(100).expect("store");
    let engineering = store.create_area("Engenharia", None).expect("area").expect("made");
    let payments = store.create_area("Pagamentos", Some(&engineering)).expect("area").expect("made");
    let ana = UserId("u-ana".into());
    store.set_member(&payments, &ana, TeamRole::Lead).expect("member");
    assert_eq!(teams_of(&store, &ana), [engineering.clone(), payments.clone()]);
    let held = store.memberships_of(&ana).expect("held");
    assert_eq!(held.iter().find(|found| found.team == engineering).map(|found| found.role), Some(TeamRole::Member));
    let directory = store.directory().expect("directory");
    assert_eq!(directory.path(&payments), "Engenharia / Pagamentos");
    assert_eq!(directory.held_by(&ana)[1].via.as_deref(), Some(payments.as_str()));
}

#[test]
fn an_area_that_is_a_member_of_another_passes_its_people_on() {
    let store = Store::in_memory(100).expect("store");
    let on_call = store.create_area("Plantão", None).expect("area").expect("made");
    let payments = store.create_area("Pagamentos", None).expect("area").expect("made");
    let bia = UserId("u-bia".into());
    store.set_member(&payments, &bia, TeamRole::Member).expect("member");
    assert_eq!(store.nest_area(&on_call, &payments).expect("nested"), Placed::Done);
    assert_eq!(teams_of(&store, &bia), [payments.clone(), on_call.clone()]);
    store.unnest_area(&on_call, &payments).expect("unnested");
    assert_eq!(teams_of(&store, &bia), [payments]);
}

#[test]
fn a_cycle_is_refused_whether_by_moving_or_by_nesting() {
    let store = Store::in_memory(100).expect("store");
    let a = store.create_area("A", None).expect("area").expect("made");
    let b = store.create_area("B", Some(&a)).expect("area").expect("made");
    let c = store.create_area("C", Some(&b)).expect("area").expect("made");
    assert_eq!(store.move_area(&a, Some(&c)).expect("move"), Placed::Cycle);
    assert_eq!(store.move_area(&a, Some(&a)).expect("move"), Placed::Cycle);
    assert_eq!(store.nest_area(&c, &a).expect("nest"), Placed::Cycle);
    assert_eq!(store.nest_area(&b, &b).expect("nest"), Placed::Cycle);
    assert_eq!(store.move_area(&c, None).expect("move"), Placed::Done);
    assert_eq!(store.move_area(&a, Some(&c)).expect("move"), Placed::Done);
    assert_eq!(store.move_area(&a, Some("nowhere")).expect("move"), Placed::Unknown);
    assert_eq!(store.create_area("X", Some("nowhere")).expect("area"), None);
}

#[test]
fn deleting_an_area_lifts_its_children_to_its_parent() {
    let store = Store::in_memory(100).expect("store");
    let top = store.create_area("Topo", None).expect("area").expect("made");
    let middle = store.create_area("Meio", Some(&top)).expect("area").expect("made");
    let low = store.create_area("Baixo", Some(&middle)).expect("area").expect("made");
    store.nest_area(&top, &middle).expect("nested");
    store.delete_team(&middle).expect("deleted");
    let directory = store.directory().expect("directory");
    assert_eq!(directory.area(&low).and_then(|area| area.parent.clone()), Some(top));
    assert!(directory.nested.is_empty());
}

#[test]
fn area_ids_come_from_the_name_and_never_repeat() {
    let store = Store::in_memory(100).expect("store");
    assert_eq!(slug("Pagamentos Ágeis"), "pagamentos-ageis");
    assert_eq!(slug("!!!"), "area");
    let first = store.create_area("Loja", None).expect("area").expect("made");
    let second = store.create_area("Loja", None).expect("area").expect("made");
    assert_ne!(first, second);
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
    let area = store.create_area("Loja", None).expect("area").expect("made");
    store.set_member(&area, &UserId("u-2".into()), TeamRole::Member).expect("member");
    store.remove_person(&UserId("u-2".into())).expect("removed");
    assert!(store.user(&UserId("u-2".into())).expect("read").is_none());
    assert!(store.team_members(&area).expect("members").is_empty());
    assert_eq!(store.people(0).expect("people").len(), 2);
}
