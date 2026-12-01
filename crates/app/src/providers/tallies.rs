use std::collections::HashMap;
use std::sync::Mutex;

use database::args;
use domain::provider::ModelProvider;
use domain::routing_rules::Window;
use platform::sync::Locked;

use crate::db::Db;
use crate::shared::Shared;
use crate::shared::documents::Documents;

const LIMITS: &str = "plan limits";

pub(crate) trait Tallies: Send + Sync {
    fn next(&self, name: &str) -> u64;
    fn all(&self, prefix: &str) -> HashMap<String, u64>;
    fn windows(&self, provider: ModelProvider, account: &str) -> Vec<Window>;
    fn keep_windows(&self, provider: ModelProvider, account: &str, windows: Vec<Window>);
}

#[derive(Debug, Default)]
pub(crate) struct InMemoryTallies {
    counted: Mutex<HashMap<String, u64>>,
    used: Mutex<HashMap<(ModelProvider, String), Vec<Window>>>,
}

impl Tallies for InMemoryTallies {
    fn next(&self, name: &str) -> u64 {
        let mut counted = self.counted.locked();
        let counter = counted.entry(name.to_owned()).or_default();
        *counter += 1;
        *counter - 1
    }

    fn all(&self, prefix: &str) -> HashMap<String, u64> {
        let counted = self.counted.locked();
        counted.iter().filter_map(|(name, value)| Some((name.strip_prefix(prefix)?.to_owned(), *value))).collect()
    }

    fn windows(&self, provider: ModelProvider, account: &str) -> Vec<Window> {
        self.used.locked().get(&(provider, account.to_owned())).cloned().unwrap_or_default()
    }

    fn keep_windows(&self, provider: ModelProvider, account: &str, windows: Vec<Window>) {
        self.used.locked().insert((provider, account.to_owned()), windows);
    }
}

pub(crate) struct DbTallies {
    db: Db,
    documents: Documents,
    here: InMemoryTallies,
}

type KeptWindow = (String, String, f64);

fn of(provider: ModelProvider, account: &str) -> String {
    format!("{}/{account}", provider.id())
}

impl DbTallies {
    pub(crate) fn on(shared: &Shared) -> Self {
        Self { db: shared.db.clone(), documents: shared.documents(), here: InMemoryTallies::default() }
    }
}

impl Tallies for DbTallies {
    fn next(&self, name: &str) -> u64 {
        let counted = self.db.transact(|conn| {
            conn.one::<u64>(
                "INSERT INTO tallies (name, value) VALUES (?1, 1)
                 ON CONFLICT (name) DO UPDATE SET value = tallies.value + 1 RETURNING value",
                args![name],
            )
        });
        match counted {
            Ok(value) => value.unwrap_or(1).saturating_sub(1),
            Err(error) => {
                tracing::warn!(%error, name, "a turn could not be counted for every server; counting here");
                self.here.next(name)
            }
        }
    }

    fn all(&self, prefix: &str) -> HashMap<String, u64> {
        let found = self.db.read(|conn| {
            let sql = "SELECT name, value FROM tallies WHERE SUBSTR(name, 1, LENGTH(?1)) = ?1";
            let rows = conn.query(sql, args![prefix])?;
            rows.iter()
                .map(|row| Ok((row.get::<String>(0)?.chars().skip(prefix.chars().count()).collect(), row.get(1)?)))
                .collect::<database::Result<HashMap<String, u64>>>()
        });
        found.unwrap_or_else(|error| {
            tracing::warn!(%error, "the turns of every server could not be read; using the ones counted here");
            self.here.all(prefix)
        })
    }

    fn windows(&self, provider: ModelProvider, account: &str) -> Vec<Window> {
        let kept = self.documents.read::<Vec<KeptWindow>>(LIMITS, &of(provider, account));
        kept.unwrap_or_else(|error| {
            tracing::warn!(%error, "the limits of an AI account could not be read");
            None
        })
        .unwrap_or_default()
        .into_iter()
        .map(|(id, label, used)| Window { id, label, used })
        .collect()
    }

    fn keep_windows(&self, provider: ModelProvider, account: &str, windows: Vec<Window>) {
        let kept: Vec<KeptWindow> = windows.into_iter().map(|window| (window.id, window.label, window.used)).collect();
        let saved = self.documents.update(LIMITS, &of(provider, account), &mut |now: &mut Vec<KeptWindow>| {
            now.clone_from(&kept);
            Ok(())
        });
        if let Err(error) = saved {
            tracing::warn!(%error, "the limits of an AI account could not be kept for every server");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use domain::provider::ProviderAccount;

    use super::*;
    use crate::db::testing::{Place, on_postgres};
    use crate::providers::{DbProviderStore, ProviderStore};
    use crate::settings::{DbSettingsStore, SettingsStore};

    const KEYED: ModelProvider = ModelProvider::new("keyed");

    fn servers(place: &Place) -> [Shared; 2] {
        [Shared::on(place.open(), Path::new("/srv")), Shared::on(place.open(), Path::new("/srv"))]
    }

    fn account(label: &str) -> ProviderAccount {
        ProviderAccount {
            label: label.to_owned(),
            since_unix: 1,
            id: label.to_owned(),
            lapsed: false,
            way: String::new(),
            handle: format!("handle-{label}"),
        }
    }

    fn the_accounts_are_the_same_on_every_server(place: &Place) {
        let servers = servers(place);
        let stores: Vec<DbProviderStore> = servers.iter().map(DbProviderStore::on).collect();
        std::thread::scope(|scope| {
            for (at, store) in stores.iter().enumerate() {
                scope.spawn(move || {
                    for turn in 0..5 {
                        let added = account(&format!("{at}-{turn}"));
                        store.update(&mut |book| book.connect(KEYED, added.clone())).expect("connected");
                    }
                });
            }
        });
        let give_up = std::time::Instant::now() + std::time::Duration::from_secs(10);
        for store in &stores {
            while store.load().expect("read").accounts(KEYED).len() < 10 {
                assert!(std::time::Instant::now() < give_up, "{:?}", store.load());
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(store.load().expect("read").by_handle("handle-1-4").is_some());
        }
        let settings: Vec<DbSettingsStore> = servers.iter().map(DbSettingsStore::on).collect();
        settings[0].save(&serde_json::json!({"a": 1})).expect("saved");
        assert!(settings[0].save(&serde_json::json!("x".repeat(300_000))).is_err());
        let seen = || settings[1].load() == Some(serde_json::json!({"a": 1}));
        while !seen() {
            assert!(std::time::Instant::now() < give_up);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    fn turns_and_limits_are_counted_together(place: &Place) {
        let tallies: Vec<Arc<DbTallies>> = servers(place).iter().map(|shared| Arc::new(DbTallies::on(shared))).collect();
        let mut given: Vec<u64> = std::thread::scope(|scope| {
            let counting: Vec<_> = tallies
                .iter()
                .map(|one| scope.spawn(move || (0..10).map(|_| one.next("turn/rule")).collect::<Vec<u64>>()))
                .collect();
            counting.into_iter().flat_map(|one| one.join().expect("counted")).collect()
        });
        given.sort_unstable();
        assert_eq!(given, (0..20).collect::<Vec<u64>>(), "each turn is given once");
        assert_eq!(tallies[1].all("turn/"), HashMap::from([("rule".to_owned(), 20)]));
        assert!(tallies[1].windows(KEYED, "a").is_empty());
        tallies[0].keep_windows(KEYED, "a", vec![Window::new("w", "W", 42.0)]);
        let give_up = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while tallies[1].windows(KEYED, "a") != [Window::new("w", "W", 42.0)] {
            assert!(std::time::Instant::now() < give_up);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn accounts() {
        the_accounts_are_the_same_on_every_server(&Place::file());
    }

    #[test]
    fn counted() {
        turns_and_limits_are_counted_together(&Place::file());
    }

    on_postgres!(
        accounts_on_postgres => the_accounts_are_the_same_on_every_server,
        counted_on_postgres => turns_and_limits_are_counted_together,
    );
}
