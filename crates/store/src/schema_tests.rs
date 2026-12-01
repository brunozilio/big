use std::path::PathBuf;
use std::sync::Barrier;

use database::{Database, Target};
use domain::principal::UserId;

use super::MIGRATIONS;
use crate::Store;
use crate::directory_pages::{GroupsIn, PeopleIn, Search, people_asked, statement};

const URL: &str = "DATABASE_TEST_URL";

enum Place {
    File(tempfile::TempDir),
    Postgres { admin: String, schema: String },
}

fn connected(url: &str) -> Database {
    Database::postgres(&Target { url: url.to_owned(), ca_file: String::new() }).expect("the test server")
}

impl Place {
    fn file() -> Self {
        Self::File(tempfile::tempdir().expect("folder"))
    }

    fn postgres() -> Option<Self> {
        let admin = std::env::var(URL).ok().filter(|url| !url.trim().is_empty())?;
        let folder = tempfile::tempdir().expect("a name of its own");
        let name = folder.path().file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
        let kept: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
        let schema = format!("s_{}_{kept}", std::process::id());
        connected(&admin).write(|conn| conn.batch(&format!("CREATE SCHEMA {schema}"))).expect("schema");
        Some(Self::Postgres { admin, schema })
    }

    fn database(&self) -> Database {
        match self {
            Self::File(folder) => {
                let file: PathBuf = folder.path().join("app.db");
                Database::sqlite(&file).expect("the file opens")
            }
            Self::Postgres { admin, schema } => {
                let joint = if admin.contains('?') { '&' } else { '?' };
                connected(&format!("{admin}{joint}options=-csearch_path%3D{schema}"))
            }
        }
    }

    fn written_at(&self, step: &str, rows: &str) {
        let at = MIGRATIONS.iter().position(|found| found.contains(step)).expect("the step");
        let database = self.database();
        database.migrate("store_schema", &MIGRATIONS[..at]).expect("older schema");
        database.write(|conn| conn.batch(rows)).expect("older rows");
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Self::Postgres { admin, schema } = self {
            let _ = connected(admin).write(|conn| conn.batch(&format!("DROP SCHEMA IF EXISTS {schema} CASCADE")));
        }
    }
}

const PUBLISHED: &[u64] = &[
    0x4de6_ce09_360c_98ff,
    0x654b_d751_298e_a176,
    0x98f5_d1ec_cfd6_aa57,
    0xfbb2_6223_eab4_44a3,
    0x4e04_c25c_288f_cd80,
    0x996f_685d_638a_caf7,
    0x169e_a2c4_521a_c5a9,
    0xeb03_a06e_7343_2ced,
    0x5d13_677b_9392_0076,
    0x7a52_a48f_ecdf_d99f,
    0x514c_5bbd_cb93_4697,
    0x1b40_d1a2_47b8_3597,
    0xaf2c_a6b2_5612_620c,
    0x4228_2c44_7d1a_a3eb,
    0x3715_d8b1_3ed8_c9f9,
    0xcc51_ba3d_eeac_12ba,
    0x9f3e_e692_52a4_83ac,
    0x1b9d_4e8f_607d_3351,
    0x37ce_e27a_77cf_4cac,
    0xe4b6_ea8e_f193_f6fd,
    0x6cae_751a_c9f8_d89b,
    0xb7f4_5a29_f7ae_56e3,
    0xc7d5_255b_817c_edc3,
    0x6b4a_4a4b_8965_c224,
    0x9aca_92b1_3155_e481,
    0x9c92_330b_fcba_7087,
    0x8138_e29c_cb63_4a62,
    0x48fa_9cd1_f964_451c,
    0x2cb0_0961_5143_f147,
    0x1fe9_a5d7_2f7d_8ca5,
    0xfeb4_18b4_1966_31ce,
    0xded2_7d80_dc3f_6b98,
    0x5ea9_a034_ec8b_bd38,
    0xaf2b_38b8_915b_b574,
    0x04d4_7644_e08b_5da7,
    0xb166_996d_0c58_c9a1,
    0x742f_5dcf_8e2a_c9fb,
    0x5640_ad7b_3973_8efe,
    0xf6b9_9bf9_983a_febd,
    0x54fd_8f2e_4b2d_0842,
    0xad73_3ee2_1b0d_06e8,
    0x22b5_b25e_db6f_f57f,
    0x9935_0782_e923_7426,
    0xfaf9_04ff_ea86_7cc6,
];

#[test]
fn a_step_that_does_more_than_add_is_declared_as_one_an_older_server_cannot_read() {
    assert!(super::STEPS.declared_right(), "set READABLE_FROM to the number of steps an instance must know");
}

#[test]
fn a_published_migration_is_never_edited() {
    let written: Vec<u64> = MIGRATIONS.iter().map(|migration| database::fingerprint(migration)).collect();
    assert_eq!(written, PUBLISHED, "add a migration at the end, with its fingerprint; the others stay as published");
}

#[test]
fn a_database_from_before_the_application_column_takes_audit_entries_again() {
    let database = Database::sqlite_in_memory().expect("database");
    let former: Vec<String> =
        MIGRATIONS.iter().map(|step| step.replace(&format!("    {};\n", super::APPLICATION_COLUMN), "")).collect();
    let former: Vec<&str> = former.iter().map(String::as_str).collect();
    assert_ne!(former, MIGRATIONS, "the older schema has no such column");
    database.migrate("store_schema", &former).expect("older schema");
    let write = |conn: &mut dyn database::Conn| {
        conn.batch(
            "INSERT INTO audit_trail (at, action, detail, prev, hash, application) VALUES (1, 'a', '{}', '', 'h', 'x')",
        )
    };
    assert!(database.write(write).is_err(), "the older schema refuses the entry");
    super::migrate(&database).expect("repaired");
    database.write(write).expect("written");
    super::migrate(&database).expect("repaired once");
}

const BEFORE_THE_DIRECTORY: &str = "CREATE TABLE users_next";
const BEFORE_THE_GROUPS: &str = "CREATE TABLE directory_groups";

const OLD_ROWS: &str = "
    INSERT INTO users (id, email, name, created, seen) VALUES ('u-1', 'ana@example.com', 'Ána', 1, 1);
    INSERT INTO users (id, email, name, created, seen) VALUES ('u-2', 'bia@example.com', '', 2, 3);
    INSERT INTO user_roles (\"user\", source, role) VALUES ('u-2', 'sso', 'member');
    INSERT INTO teams (id, name) VALUES ('eng', 'Engenharia');
    INSERT INTO teams (id, name) VALUES ('loja', 'Operações');
    INSERT INTO team_members (team, \"user\", role) VALUES ('loja', 'u-1', 'lead');
    INSERT INTO team_members (team, \"user\", role) VALUES ('loja', 'u-2', 'member');
    INSERT INTO ownership (kind, id, owner) VALUES ('connection', 'c-1', 'team:loja');
    INSERT INTO ownership (kind, id, owner) VALUES ('connection', 'c-2', 'u-1');
    INSERT INTO service_accounts (key, owner) VALUES ('service:workflow:x', 'team:loja');
    INSERT INTO owner_grants (grantor, grantee) VALUES ('team:eng', 'team:loja');
    INSERT INTO spend (at, item, step, agent, application, owner, origin, micros, unpriced)
      VALUES (1, 'i', 's', 'a', '', 'team:loja', 'step', 5, 0);
    INSERT INTO ai_rules (position, id, data) VALUES (0, 'r',
      '{\"id\":\"r\",\"when\":[{\"field\":\"team\",\"values\":[\"loja\"]},{\"field\":\"role\",\"values\":[\"team\"]}],\"use\":[]}');
";

const NESTED_ROWS: &str = "
    UPDATE teams SET parent = 'eng' WHERE id = 'loja';
    INSERT INTO team_groups (team, member) VALUES ('eng', 'loja');
    INSERT INTO users (id, email, name, created, seen) VALUES ('u-3', NULL, 'Caio', 1, 1);
";

fn search(text: &str) -> Search {
    Search { text: text.into(), limit: 9, ..Search::default() }
}

fn found(store: &Store, within: PeopleIn<'_>, text: &str) -> Vec<String> {
    let page = store.people_page(within, &search(text)).expect("people");
    page.items.into_iter().map(|entry| entry.principal.user.0).collect()
}

fn carried(store: &Store) {
    let ana = store.user(&UserId("u-1".into())).expect("read").expect("kept");
    assert_eq!((ana.email.as_str(), ana.name.as_str()), ("ana@example.com", "Ána"));
    let groups = store.groups_page(GroupsIn::Directory, &search("")).expect("groups").items;
    assert_eq!(groups.iter().map(|group| group.name.as_str()).collect::<Vec<_>>(), ["Engenharia", "Operações"]);
    let held = store.memberships_of(&UserId("u-1".into())).expect("held");
    assert_eq!(held.iter().map(|found| (found.group.as_str(), found.role.key())).collect::<Vec<_>>(), [("loja", "lead")]);
    assert_eq!(store.owner_of("connection", "c-1").expect("owner"), "group:loja");
    assert_eq!(store.owner_of("connection", "c-2").expect("owner"), "u-1");
    assert_eq!(store.service_owner("service:workflow:x").expect("service"), Some("group:loja".to_owned()));
    assert_eq!(store.grants_from("group:eng").expect("grants"), ["group:loja"]);
    let spent: Vec<String> = store.database().read(|conn| conn.all("SELECT owner FROM spend", &[])).expect("spend");
    assert_eq!(spent, ["group:loja"]);
    let book = store.ai_routing(&domain::routing_rules::Upgrade::default()).expect("rules");
    let when = &book.rules[0].when;
    assert_eq!((when[0].field.as_str(), when[1].field.as_str(), when[1].values[0].as_str()), ("group", "role", "team"));
    assert!(store.is_external(&UserId("u-2".into())).expect("read") && !store.is_external(&ana.user).expect("read"));
    assert_eq!(found(store, PeopleIn::Group("loja"), "ANA"), ["u-1"]);
    assert_eq!(found(store, PeopleIn::Directory, "bia@ex"), ["u-2"]);
    let operations = store.groups_page(GroupsIn::Directory, &search("operacoes")).expect("groups").items;
    assert_eq!(operations.len(), 1);
    let again = store.ensure_user(&ana, 9).expect("signs in after the migration");
    assert_eq!(again.user.as_str(), "u-1");
}

fn teams_become_groups(place: &Place) {
    place.written_at(BEFORE_THE_DIRECTORY, OLD_ROWS);
    carried(&Store::with_database(place.database(), 100).expect("migrated"));
    carried(&Store::with_database(place.database(), 100).expect("opened again"));
}

fn nested_teams_become_flat_groups(place: &Place) {
    place.written_at(BEFORE_THE_GROUPS, &format!("{OLD_ROWS}{NESTED_ROWS}"));
    let store = Store::with_database(place.database(), 100).expect("migrated");
    carried(&store);
    assert_eq!(found(&store, PeopleIn::Directory, "caio"), ["u-3"], "a person without e-mail is kept");
    assert!(found(&store, PeopleIn::Group("eng"), "").is_empty(), "only direct members stay");
}

fn servers_starting_together_migrate_once(place: &Place) {
    place.written_at(BEFORE_THE_DIRECTORY, OLD_ROWS);
    let start = Barrier::new(4);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let database = place.database();
                start.wait();
                let store = Store::with_database(database, 100).expect("each server starts");
                assert_eq!(found(&store, PeopleIn::Directory, "ana"), ["u-1"]);
            });
        }
    });
    carried(&Store::with_database(place.database(), 100).expect("after all"));
}

macro_rules! scenarios {
    ($($name:ident),+ $(,)?) => {
        mod on_sqlite {
            $(
                #[test]
                fn $name() {
                    super::$name(&super::Place::file());
                }
            )+
        }

        mod on_postgres {
            $(
                #[test]
                #[ignore = "runs against the PostgreSQL named by DATABASE_TEST_URL"]
                fn $name() {
                    if let Some(place) = super::Place::postgres() {
                        super::$name(&place);
                    }
                }
            )+
        }
    };
}

scenarios!(teams_become_groups, nested_teams_become_flat_groups, servers_starting_together_migrate_once);

fn a_store_with_routines_drops_them_and_keeps_the_rest(place: &Place) {
    place.written_at(
        "DROP TABLE routines",
        "INSERT INTO users (id, email, name, created, seen, sort_key, search) VALUES ('u-1', 'a@example.com', 'Ana', 1, 1, 'ana', 'ana');
        INSERT INTO routines (id, version, owner, status, data, at) VALUES ('r-1', 1, 'u-1', 'active', '{}', 1);
        INSERT INTO routines (id, version, owner, status, data, at) VALUES ('r-1', 2, 'u-1', 'failed', '{}', 2)",
    );
    let held = |store: &Store| store.database().read(|conn| conn.query("SELECT id FROM routines", &[])).is_ok();
    let store = Store::with_database(place.database(), 100).expect("upgraded");
    assert!(store.user(&UserId("u-1".into())).expect("read").is_some(), "what was there stays");
    assert!(!held(&store), "the table is gone");
    let again = Store::with_database(place.database(), 100).expect("opened again");
    assert!(!held(&again) && again.user(&UserId("u-1".into())).expect("read").is_some());
}

#[test]
fn an_older_store_loses_the_routines() {
    a_store_with_routines_drops_them_and_keeps_the_rest(&Place::file());
}

#[test]
#[ignore = "runs against the PostgreSQL named by DATABASE_TEST_URL"]
fn an_older_postgres_loses_the_routines() {
    let Some(place) = Place::postgres() else { return };
    a_store_with_routines_drops_them_and_keeps_the_rest(&place);
}

const CROWD: &str = "
    INSERT INTO users (id, email, name, created, seen, sort_key, search)
      SELECT 'u-' || n, 'p' || n || '@example.com', 'Nome ' || n, 1, 1, 'nome ' || n, 'nome ' || n || ' p' || n
      FROM generate_series(1, 5000) n;
    INSERT INTO person_terms (term, sort_key, id)
      SELECT DISTINCT SUBSTR(u.search, k, l), u.sort_key, u.id
      FROM users u, generate_series(1, 30) k, generate_series(1, 3) l WHERE k + l - 1 <= LENGTH(u.search);
    INSERT INTO group_members (group_id, \"user\", role) VALUES ('g', 'u-7', 'member');
    ANALYZE users;
    ANALYZE person_terms;
    ANALYZE group_members;
";

#[test]
#[ignore = "runs against the PostgreSQL named by DATABASE_TEST_URL"]
fn with_thousands_of_people_postgres_seeks_an_index_for_a_search_a_page_and_the_members_of_a_group() {
    let Some(place) = Place::postgres() else { return };
    let store = Store::with_database(place.database(), 100).expect("store");
    store.database().write(|conn| conn.batch(CROWD)).expect("a crowd");
    let plan = |within: PeopleIn<'_>, scope: &str, searched: &[&str]| -> String {
        let mut bound = database::args![scope, "nome 2", "u-2", 51].to_vec();
        bound.extend(searched.iter().map(|text| database::Value::Text((*text).to_owned())));
        let length = searched.last().map_or(0, |text| text.len());
        let sql = format!("EXPLAIN {}", statement(&people_asked(within), length));
        let rows = store.database().read(|conn| conn.query(&sql, &bound)).expect("plan");
        rows.iter().map(|row| row.get::<String>(0).expect("line")).collect::<Vec<_>>().join("\n")
    };
    for shown in [
        plan(PeopleIn::Directory, "", &["499"]),
        plan(PeopleIn::Directory, "", &["499", "4999"]),
        plan(PeopleIn::Directory, "", &["nom", "nome"]),
        plan(PeopleIn::OutOf("g"), "g", &["499", "e 4999"]),
        plan(PeopleIn::Directory, "", &[]),
        plan(PeopleIn::Group("g"), "g", &[]),
    ] {
        assert!(!shown.contains("Seq Scan on users") && !shown.contains("Seq Scan on person_terms"), "{shown}");
    }
    let last = Search { text: "4999".into(), limit: 9, ..Search::default() };
    assert_eq!(store.people_page(PeopleIn::Directory, &last).expect("found").items[0].principal.user.as_str(), "u-4999");
}
