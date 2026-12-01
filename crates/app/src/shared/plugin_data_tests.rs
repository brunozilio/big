use std::path::Path;

use super::*;
use crate::db::testing::{Place, on_postgres};
use crate::secrets::RowSecretStore;

const SECRET: &str = "very-secret-value";

fn opened(place: &Place) -> PluginData {
    let shared = Shared::on(place.open(), Path::new("/srv"));
    let secrets = RowSecretStore::open(&shared, [7; 32], None).expect("secrets");
    PluginData::on(&shared, Arc::new(secrets))
}

fn saving(text: &str, secret: bool) -> Saving<'_> {
    Saving { text, secret, seen: None }
}

fn clear(place: &Place) -> String {
    let bodies = place.open().read(|conn| conn.all::<String>("SELECT body FROM kept_documents", &[])).expect("rows");
    let sealed = place.open().read(|conn| conn.all::<String>("SELECT sealed FROM sealed_secrets", &[])).expect("rows");
    [bodies, sealed].concat().join("\n")
}

fn what_a_plugin_saves_is_read_on_every_server_and_a_secret_is_sealed(place: &Place) {
    let (one, two) = (opened(place), opened(place));
    assert_eq!(two.saved("agents.a", "k"), Ok(None));
    let first = one.save("agents.a", "k", &saving("plain", false)).expect("saved");
    let found = two.saved("agents.a", "k").expect("read").expect("there");
    assert_eq!((found.text.as_str(), found.secret, &found.revision), ("plain", false, &first));
    let second = two.save("agents.a", "k", &saving(SECRET, true)).expect("sealed");
    let found = one.saved("agents.a", "k").expect("read").expect("there");
    assert_eq!((found.text.as_str(), found.secret), (SECRET, true));
    assert!(!clear(place).contains(SECRET) && !clear(place).contains("plain"));
    one.save("agents.a", "other", &saving("x", false)).expect("other");
    one.save("agents.ab", "theirs", &saving("x", false)).expect("theirs");
    assert_eq!(two.keys("agents.a"), Ok(vec!["k".to_owned(), "other".to_owned()]));
    assert!(one.discard("agents.a", "k", Some(&first)).is_err());
    one.discard("agents.a", "k", Some(&second)).expect("gone");
    assert_eq!((two.saved("agents.a", "k"), two.keys("agents.a")), (Ok(None), Ok(vec!["other".to_owned()])));
    let left = place.open().read(|conn| conn.one::<i64>("SELECT COUNT(*) FROM sealed_secrets", &[])).expect("count");
    assert_eq!(left, Some(0), "no former secret is left");
}

fn one_of_the_writes_made_over_the_same_revision_wins(place: &Place) {
    let servers = [opened(place), opened(place)];
    let first = servers[0].save("agents.a", "k", &saving("0", true)).expect("saved");
    let wins = std::thread::scope(|scope| {
        let first = first.as_str();
        let tries: Vec<_> = servers
            .iter()
            .enumerate()
            .map(|(at, server)| {
                scope.spawn(move || {
                    let text = format!("by {at}");
                    server.save("agents.a", "k", &Saving { text: &text, secret: true, seen: Some(first) }).is_ok()
                })
            })
            .collect();
        tries.into_iter().map(|one| one.join().expect("joined")).filter(|won| *won).count()
    });
    assert_eq!(wins, 1);
    let texts = servers.map(|server| server.saved("agents.a", "k").expect("read").expect("there").text);
    assert_eq!(texts[0], texts[1]);
}

#[test]
fn a_file_database_keeps_it_the_same_way() {
    what_a_plugin_saves_is_read_on_every_server_and_a_secret_is_sealed(&Place::file());
    one_of_the_writes_made_over_the_same_revision_wins(&Place::file());
}

on_postgres! {
    it_is_read_on_every_server_over_postgres => what_a_plugin_saves_is_read_on_every_server_and_a_secret_is_sealed,
    one_write_wins_over_postgres => one_of_the_writes_made_over_the_same_revision_wins,
}
