use std::sync::Arc;

use database::{Database, Target};
use store::Store;

pub struct Place {
    pub servers: [Arc<Store>; 2],
    _folder: Option<tempfile::TempDir>,
    dropped: Option<(String, String)>,
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some((url, schema)) = self.dropped.take() {
            run(&url, &format!("DROP SCHEMA IF EXISTS {schema} CASCADE"));
        }
    }
}

fn run(url: &str, sql: &str) {
    let admin = Database::postgres(&Target { url: url.to_owned(), ca_file: String::new() }).expect("the database");
    admin.write(|conn| conn.batch(sql)).expect("the statement runs");
}

pub fn sqlite() -> Place {
    let folder = tempfile::tempdir().expect("a folder");
    let open = || Arc::new(Store::open(&folder.path().join("app.db"), 0).expect("store"));
    Place { servers: [open(), open()], _folder: Some(folder), dropped: None }
}

pub fn postgres() -> Option<Place> {
    let url = platform::environment::var("DATABASE_TEST_URL").filter(|url| !url.is_empty())?;
    let schema = format!("t_{}_{}", std::process::id(), jiff::Timestamp::now().as_nanosecond());
    run(&url, &format!("CREATE SCHEMA {schema}"));
    let joint = if url.contains('?') { '&' } else { '?' };
    let target = Target { url: format!("{url}{joint}options=-csearch_path%3D{schema}"), ca_file: String::new() };
    let open = || {
        let database = Database::postgres(&target).expect("the database").scoped("store", 4);
        Arc::new(Store::with_database(database, 0).expect("store"))
    };
    Some(Place { servers: [open(), open()], _folder: None, dropped: Some((url, schema)) })
}
