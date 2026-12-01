use std::path::Path;
use std::sync::Arc;

use connectors::{Http, Provider, ReqwestHttp};
use database::{Database, Target};
use store::Store;

fn configured(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map(|text| text.trim().to_owned()).map_err(|error| format!("{path}: {error}"))
}

pub fn configured_database() -> bool {
    configured(brand::database::URL.get()).is_some() || configured(brand::database::URL_FILE.get()).is_some()
}

pub type Reach = Arc<dyn Fn() -> Result<Arc<dyn Http>, String> + Send + Sync>;

pub fn password_in(secret: &str, field: &str) -> String {
    if field.is_empty() {
        return secret.to_owned();
    }
    serde_json::from_str::<serde_json::Value>(secret)
        .ok()
        .and_then(|value| value[field].as_str().map(str::to_owned))
        .unwrap_or_else(|| secret.to_owned())
}

fn reader(named: &str, providers: &[Arc<dyn Provider>]) -> Result<Arc<dyn Provider>, String> {
    let found = providers.iter().find(|provider| provider.descriptor().key.as_str() == named);
    let provider = found.ok_or_else(|| format!("no connector is called {named}"))?;
    if provider.secrets().is_none() {
        return Err(format!("the connector {named} does not read secrets"));
    }
    Ok(Arc::clone(provider))
}

fn holder(reference: &str, providers: &[Arc<dyn Provider>]) -> Result<Arc<dyn Provider>, String> {
    let holding: Vec<&Arc<dyn Provider>> = providers
        .iter()
        .filter(|provider| provider.secrets().is_some_and(|secrets| secrets.holds(reference)))
        .collect();
    let named = |listed: &[&Arc<dyn Provider>]| -> String {
        listed.iter().map(|provider| provider.descriptor().key.as_str().to_owned()).collect::<Vec<_>>().join(", ")
    };
    match holding.as_slice() {
        [only] => Ok(Arc::clone(only)),
        [] => Err(format!(
            "no connector says it holds the secret {reference}: name one in password_connector of the [database] section"
        )),
        several => Err(format!(
            "the connectors {} all hold the secret {reference}: name one in password_connector of the [database] section",
            named(several)
        )),
    }
}

fn chosen(
    configured: Option<String>,
    reference: &str,
    providers: &[Arc<dyn Provider>],
) -> Result<Arc<dyn Provider>, String> {
    match configured {
        Some(named) => reader(&named, providers),
        None => holder(reference, providers),
    }
}

pub fn read_with(provider: Arc<dyn Provider>, reference: String, field: String, reach: Reach) -> database::Password {
    Arc::new(move || {
        let secrets = provider.secrets().ok_or("the connector does not read secrets")?;
        let http = reach()?;
        let runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|error| error.to_string())?;
        let secret = runtime.block_on(secrets.secret(http.as_ref(), &reference)).map_err(|error| error.message)?;
        Ok(password_in(&secret, &field))
    })
}

fn reached() -> Result<Arc<dyn Http>, String> {
    let http = ReqwestHttp::blocking(brand::database::PASSWORD_BLOCKED.get()).map_err(|error| error.message)?;
    Ok(Arc::new(http))
}

fn password(providers: &[Arc<dyn Provider>]) -> Result<Option<database::Password>, String> {
    let Some(file) = configured(brand::database::PASSWORD_SECRET_FILE.get()) else { return Ok(None) };
    let reference = read(&file)?;
    let provider = chosen(configured(brand::database::PASSWORD_CONNECTOR.get()), &reference, providers)
        .map_err(|error| format!("{file}: {error}"))?;
    let field = brand::database::PASSWORD_FIELD.trim().to_owned();
    Ok(Some(read_with(provider, reference, field, Arc::new(reached))))
}

pub fn opened(target: &Target, password: Option<database::Password>) -> Result<Database, String> {
    let opened = match password {
        Some(password) => Database::postgres_with_password(target, password),
        None => Database::postgres(target),
    };
    opened.map_err(|error| format!("the database could not be opened: {error}"))
}

fn url_in(direct: &str, file: &str) -> Result<String, String> {
    match configured(file) {
        Some(file) => read(&file),
        None => configured(direct).ok_or_else(|| "no database configured".into()),
    }
}

pub fn connect(providers: &[Arc<dyn Provider>], scope: &str) -> Result<Database, String> {
    let url = url_in(brand::database::URL.get(), brand::database::URL_FILE.get())?;
    let target = Target { url, ca_file: configured(brand::database::CA_FILE.get()).unwrap_or_default() };
    let most = brand::database::CONNECTIONS.trim().parse().unwrap_or(database::CONNECTIONS);
    opened(&target, password(providers)?).map(|opened| opened.scoped(scope, most))
}

pub fn copy_local(data: &Path, store: &Store) -> Result<(), String> {
    let file = data.join("app.db");
    if !file.is_file() {
        return Ok(());
    }
    let source = Store::open(&file, 0).map_err(|error| format!("the local database could not be read: {error}"))?;
    match database::copy_into(source.database(), store.database(), &app::IMPORTED_TABLES) {
        Ok(Some(copied)) => tracing::info!(tables = copied.tables, rows = copied.rows, "the local database was copied"),
        Ok(None) => {}
        Err(error) => return Err(format!("the local database could not be copied: {error}")),
    }
    Ok(())
}

#[cfg(test)]
mod secret_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_urls_support_direct_configuration_and_secret_files() {
        assert_eq!(url_in(" postgres://host/db ", "").expect("url"), "postgres://host/db");
        let file = tempfile::NamedTempFile::new().expect("file");
        std::fs::write(file.path(), "postgres://other/db\n").expect("url");
        assert_eq!(url_in("postgres://host/db", &file.path().to_string_lossy()).expect("file"), "postgres://other/db");
        assert!(url_in("", "").is_err());
    }

    #[test]
    fn a_failed_migration_is_reported_and_keeps_the_original_data() {
        let data = tempfile::tempdir().expect("data");
        let source = Store::open(&data.path().join("app.db"), 0).expect("source");
        source.set_preference("kept", &serde_json::json!("from the file")).expect("preference");
        drop(source);
        let target = Store::in_memory(0).expect("target");
        let error = copy_local(data.path(), &target).expect_err("unsupported target");
        assert!(error.contains("SQLite to PostgreSQL"));
        let source = Store::open(&data.path().join("app.db"), 0).expect("source");
        assert_eq!(source.preference("kept").expect("original"), Some(serde_json::json!("from the file")));
        assert!(target.preference("kept").expect("target").is_none());
    }

    fn fresh_postgres(url: &str) -> Database {
        let schema = format!("t_{}_{}", std::process::id(), jiff::Timestamp::now().as_nanosecond());
        let admin = Database::postgres(&Target { url: url.to_owned(), ca_file: String::new() })
            .unwrap_or_else(|error| panic!("{error}"));
        admin.write(|conn| conn.batch(&format!("CREATE SCHEMA {schema}"))).unwrap_or_else(|error| panic!("{error}"));
        let joined = if url.contains('?') { '&' } else { '?' };
        let target = Target { url: format!("{url}{joined}options=-csearch_path%3D{schema}"), ca_file: String::new() };
        Database::postgres(&target).unwrap_or_else(|error| panic!("{error}"))
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
    async fn the_local_file_is_copied_and_the_turn_moves_to_the_new_server() {
        let Some(url) = platform::environment::var("DATABASE_TEST_URL") else { return };
        let data = tempfile::tempdir().unwrap_or_else(|_| unreachable!());
        let local = Store::open(&data.path().join("app.db"), 0).unwrap_or_else(|error| panic!("{error}"));
        local.set_preference("kept", &serde_json::json!("from the file")).unwrap_or_else(|error| panic!("{error}"));
        drop(local);
        let store = Arc::new(Store::with_database(fresh_postgres(&url), 0).unwrap_or_else(|error| panic!("{error}")));
        copy_local(data.path(), &store).expect("copy");
        assert_eq!(store.preference("kept").ok().flatten(), Some(serde_json::json!("from the file")));
        let old = crate::coordination::lease();
        crate::coordination::take_turn(&store, &old).await;
        let stepped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = Arc::clone(&stepped);
        crate::coordination::keep_turn(Arc::clone(&store), old, move || {
            seen.store(true, std::sync::atomic::Ordering::SeqCst)
        });
        let new = database::Lease::new(brand::coordination::NAME.get(), "new", 15);
        let waited =
            tokio::time::timeout(std::time::Duration::from_secs(20), crate::coordination::take_turn(&store, &new))
                .await;
        assert!(waited.is_ok(), "the new server never got the turn");
        assert!(stepped.load(std::sync::atomic::Ordering::SeqCst));
        assert!(crate::coordination::draining());
    }
}
