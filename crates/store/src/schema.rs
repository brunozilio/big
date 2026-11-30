use database::{Database, Dialect};

const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE work_events (
        item TEXT NOT NULL,
        seq INTEGER NOT NULL,
        event TEXT NOT NULL,
        at INTEGER NOT NULL,
        PRIMARY KEY (item, seq)
    ) WITHOUT ROWID;
    CREATE TABLE items (
        id TEXT PRIMARY KEY,
        workflow TEXT NOT NULL,
        parent TEXT,
        version INTEGER NOT NULL,
        ended INTEGER NOT NULL,
        state TEXT NOT NULL
    );
    CREATE TABLE snapshots (
        item TEXT NOT NULL,
        seq INTEGER NOT NULL,
        state TEXT NOT NULL,
        PRIMARY KEY (item, seq)
    ) WITHOUT ROWID;
    CREATE TABLE connections (
        id TEXT PRIMARY KEY,
        provider TEXT NOT NULL,
        label TEXT NOT NULL,
        account TEXT,
        capabilities TEXT NOT NULL,
        settings TEXT NOT NULL
    );
    CREATE TABLE seen_events (
        connection TEXT NOT NULL,
        id TEXT NOT NULL,
        at INTEGER NOT NULL,
        PRIMARY KEY (connection, id)
    ) WITHOUT ROWID;
    CREATE TABLE event_cursors (
        connection TEXT PRIMARY KEY,
        cursor TEXT NOT NULL
    );
    CREATE TABLE branding (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
",
    "
    CREATE TABLE applications (
        id TEXT PRIMARY KEY,
        position INTEGER NOT NULL,
        data TEXT NOT NULL
    );
    CREATE TABLE preferences (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
",
    "
    CREATE TABLE factory_findings (
        id TEXT PRIMARY KEY,
        item TEXT NOT NULL,
        workflow TEXT NOT NULL,
        generation TEXT,
        kind TEXT NOT NULL,
        step TEXT NOT NULL,
        data TEXT NOT NULL,
        at INTEGER NOT NULL
    );
    CREATE INDEX factory_findings_by_step ON factory_findings (workflow, step, kind);
    CREATE TABLE factory_generations (
        version TEXT PRIMARY KEY,
        chain TEXT NOT NULL,
        files TEXT NOT NULL,
        first_seen INTEGER NOT NULL
    );
",
    "
    ALTER TABLE event_cursors ADD COLUMN moved INTEGER NOT NULL DEFAULT 0;
    CREATE INDEX seen_events_by_at ON seen_events (at);
",
    "
    CREATE TABLE archived_items (
        item TEXT PRIMARY KEY,
        at INTEGER NOT NULL
    );
",
    "
    CREATE TABLE connector_memory (
        connection TEXT NOT NULL,
        name TEXT NOT NULL,
        value TEXT NOT NULL,
        PRIMARY KEY (connection, name)
    ) WITHOUT ROWID;
",
    "
    CREATE TABLE users (
        id TEXT PRIMARY KEY,
        email TEXT NOT NULL UNIQUE,
        name TEXT NOT NULL,
        created INTEGER NOT NULL,
        seen INTEGER NOT NULL
    );
    CREATE TABLE auth_sessions (
        token TEXT PRIMARY KEY,
        \"user\" TEXT NOT NULL,
        created INTEGER NOT NULL,
        expires INTEGER NOT NULL
    );
    CREATE INDEX auth_sessions_by_user ON auth_sessions (\"user\");
    CREATE TABLE auth_codes (
        email TEXT PRIMARY KEY,
        code TEXT NOT NULL,
        expires INTEGER NOT NULL,
        attempts INTEGER NOT NULL
    );
    CREATE TABLE auth_challenges (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        data TEXT NOT NULL,
        expires INTEGER NOT NULL
    );
    CREATE TABLE passkeys (
        id TEXT PRIMARY KEY,
        \"user\" TEXT NOT NULL,
        public_key BLOB NOT NULL,
        algorithm INTEGER NOT NULL,
        counter INTEGER NOT NULL,
        name TEXT NOT NULL,
        created INTEGER NOT NULL,
        used INTEGER
    );
    CREATE INDEX passkeys_by_user ON passkeys (\"user\");
",
    "
    CREATE TABLE ownership (
        kind TEXT NOT NULL,
        id TEXT NOT NULL,
        owner TEXT NOT NULL,
        PRIMARY KEY (kind, id)
    ) WITHOUT ROWID;
    CREATE INDEX ownership_by_owner ON ownership (kind, owner);
",
    "
    CREATE TABLE git_tokens (
        token TEXT PRIMARY KEY,
        owner TEXT NOT NULL,
        connection TEXT NOT NULL
    );
",
    "
    CREATE INDEX items_by_ended ON items (ended);
",
    "
    CREATE TABLE passwords (
        \"user\" TEXT PRIMARY KEY,
        hash TEXT NOT NULL,
        changed INTEGER NOT NULL
    );
    CREATE TABLE login_failures (
        login TEXT PRIMARY KEY,
        failures INTEGER NOT NULL,
        locked_until INTEGER NOT NULL
    );
",
    "
    CREATE TABLE browser_devices (
        token TEXT PRIMARY KEY,
        device TEXT NOT NULL,
        owner TEXT NOT NULL,
        name TEXT NOT NULL,
        created INTEGER NOT NULL
    );
    CREATE INDEX browser_devices_owner ON browser_devices (owner);
",
    "
    ALTER TABLE connections ADD COLUMN seq INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE applications ADD COLUMN seq INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE factory_findings ADD COLUMN seq INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE items ADD COLUMN seq INTEGER NOT NULL DEFAULT 0;
    CREATE INDEX items_by_seq ON items (seq);
    CREATE INDEX factory_findings_by_seq ON factory_findings (seq);
",
    "
    CREATE TABLE connector_calls (
        at INTEGER NOT NULL,
        connection TEXT NOT NULL,
        action TEXT NOT NULL,
        origin TEXT,
        item TEXT,
        step TEXT,
        ok INTEGER NOT NULL
    );
    CREATE INDEX connector_calls_by_at ON connector_calls (at);
",
    "
    CREATE TABLE spend (
        at INTEGER NOT NULL,
        item TEXT NOT NULL,
        step TEXT NOT NULL,
        agent TEXT NOT NULL,
        application TEXT NOT NULL,
        owner TEXT NOT NULL,
        origin TEXT NOT NULL,
        micros INTEGER NOT NULL,
        unpriced INTEGER NOT NULL
    );
    CREATE INDEX spend_by_agent ON spend (agent, at);
    CREATE INDEX spend_by_application ON spend (application, at);
    CREATE INDEX spend_by_owner ON spend (owner, at);
    CREATE INDEX spend_by_at ON spend (at);
",
    "
    CREATE TABLE audit_trail (
        seq INTEGER PRIMARY KEY,
        at INTEGER NOT NULL,
        actor TEXT,
        subject TEXT,
        action TEXT NOT NULL,
        policy TEXT,
        outcome TEXT,
        detail TEXT NOT NULL,
        prev TEXT NOT NULL,
        hash TEXT NOT NULL
    );
    CREATE INDEX audit_trail_by_at ON audit_trail (at);
    CREATE INDEX audit_trail_by_actor ON audit_trail (actor, at);
    CREATE INDEX audit_trail_by_subject ON audit_trail (subject, at);
    CREATE INDEX audit_trail_by_action ON audit_trail (action, at);
",
    "
    ALTER TABLE audit_trail ADD COLUMN schema_version INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE audit_trail ADD COLUMN operation TEXT;
    ALTER TABLE audit_trail ADD COLUMN friendly_name TEXT;
    ALTER TABLE audit_trail ADD COLUMN policy_version TEXT;
    ALTER TABLE audit_trail ADD COLUMN decision_code TEXT;
    ALTER TABLE audit_trail ADD COLUMN layer TEXT;
    ALTER TABLE audit_trail ADD COLUMN failure_stage TEXT;
    ALTER TABLE audit_trail ADD COLUMN approval_wait_ms INTEGER;
    ALTER TABLE audit_trail ADD COLUMN authorized_by TEXT;
    ALTER TABLE audit_trail ADD COLUMN creator_type TEXT;
    ALTER TABLE audit_trail ADD COLUMN agent TEXT;
    ALTER TABLE audit_trail ADD COLUMN executor TEXT;
    ALTER TABLE audit_trail ADD COLUMN scope TEXT;
    ALTER TABLE audit_trail ADD COLUMN application TEXT;
    CREATE INDEX audit_trail_by_operation ON audit_trail (operation, at);
",
    "
    CREATE TABLE user_roles (
        \"user\" TEXT NOT NULL,
        source TEXT NOT NULL,
        role TEXT NOT NULL,
        PRIMARY KEY (\"user\", source, role)
    );
",
    "
    CREATE TABLE audit_delivery (
        sink TEXT PRIMARY KEY,
        delivered INTEGER NOT NULL,
        dropped INTEGER NOT NULL,
        attempts INTEGER NOT NULL,
        failure TEXT,
        at INTEGER NOT NULL
    );
",
    "
    CREATE TABLE IF NOT EXISTS inbox_claims (
        target TEXT PRIMARY KEY,
        item TEXT NOT NULL,
        person TEXT NOT NULL,
        name TEXT NOT NULL,
        at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS inbox_claims_by_item ON inbox_claims (item);
",
    "
    CREATE INDEX IF NOT EXISTS work_events_by_at ON work_events (at);
    CREATE INDEX IF NOT EXISTS spend_by_item ON spend (item);
",
    "
    CREATE TABLE IF NOT EXISTS execution_numbers (
        identity TEXT PRIMARY KEY,
        number INTEGER NOT NULL UNIQUE
    );
    CREATE TABLE service_accounts (
        key TEXT PRIMARY KEY,
        owner TEXT NOT NULL
    );
",
    "
    CREATE TABLE teams (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL
    );
    CREATE TABLE team_members (
        team TEXT NOT NULL,
        \"user\" TEXT NOT NULL,
        role TEXT NOT NULL,
        PRIMARY KEY (team, \"user\")
    ) WITHOUT ROWID;
    CREATE INDEX team_members_by_user ON team_members (\"user\");
    CREATE TABLE owner_grants (
        grantor TEXT NOT NULL,
        grantee TEXT NOT NULL,
        PRIMARY KEY (grantor, grantee)
    ) WITHOUT ROWID;
    CREATE INDEX owner_grants_by_grantee ON owner_grants (grantee);
",
    "
    CREATE TABLE ai_rules (
        position INTEGER PRIMARY KEY,
        id TEXT NOT NULL,
        data TEXT NOT NULL
    );
",
    "
    CREATE TABLE ai_pools (
        position INTEGER PRIMARY KEY,
        id TEXT NOT NULL,
        data TEXT NOT NULL
    );
    CREATE TABLE ai_accounts (
        account TEXT PRIMARY KEY,
        data TEXT NOT NULL
    );
",
    "
    DROP TABLE browser_devices;
    CREATE TABLE relay_devices (
        token TEXT PRIMARY KEY,
        device TEXT NOT NULL,
        owner TEXT NOT NULL,
        kind TEXT NOT NULL,
        name TEXT NOT NULL,
        created INTEGER NOT NULL
    );
    CREATE INDEX relay_devices_owner ON relay_devices (owner);
",
    "
    CREATE TABLE users_next (
        id TEXT PRIMARY KEY,
        email TEXT UNIQUE,
        name TEXT NOT NULL,
        created INTEGER NOT NULL,
        seen INTEGER NOT NULL
    );
    INSERT INTO users_next (id, email, name, created, seen) SELECT id, email, name, created, seen FROM users;
    DROP TABLE users;
    ALTER TABLE users_next RENAME TO users;
    ALTER TABLE teams ADD COLUMN parent TEXT;
    CREATE TABLE team_groups (
        team TEXT NOT NULL,
        member TEXT NOT NULL,
        PRIMARY KEY (team, member)
    ) WITHOUT ROWID;
    CREATE INDEX team_groups_by_member ON team_groups (member);
",
    "
    CREATE TABLE directory_groups (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL
    );
    INSERT INTO directory_groups (id, name) SELECT id, name FROM teams;
    CREATE TABLE group_members (
        group_id TEXT NOT NULL,
        \"user\" TEXT NOT NULL,
        role TEXT NOT NULL,
        PRIMARY KEY (group_id, \"user\")
    ) WITHOUT ROWID;
    INSERT INTO group_members (group_id, \"user\", role) SELECT team, \"user\", role FROM team_members;
    CREATE INDEX group_members_by_user ON group_members (\"user\");
    DROP TABLE team_groups;
    DROP TABLE team_members;
    DROP TABLE teams;
    UPDATE ownership SET owner = 'group:' || SUBSTR(owner, 6) WHERE owner LIKE 'team:%';
    UPDATE service_accounts SET owner = 'group:' || SUBSTR(owner, 6) WHERE owner LIKE 'team:%';
    UPDATE owner_grants SET grantor = 'group:' || SUBSTR(grantor, 6) WHERE grantor LIKE 'team:%';
    UPDATE owner_grants SET grantee = 'group:' || SUBSTR(grantee, 6) WHERE grantee LIKE 'team:%';
    UPDATE spend SET owner = 'group:' || SUBSTR(owner, 6) WHERE owner LIKE 'team:%';
    UPDATE ai_rules SET data = REPLACE(data, '\"field\":\"team\"', '\"field\":\"group\"');
    ALTER TABLE users ADD COLUMN external INTEGER NOT NULL DEFAULT 0;
    UPDATE users SET external = 1 WHERE id IN (SELECT \"user\" FROM user_roles WHERE source = 'sso');
",
    "
    ALTER TABLE users ADD COLUMN sort_key TEXT NOT NULL DEFAULT '';
    ALTER TABLE users ADD COLUMN search TEXT NOT NULL DEFAULT '';
    ALTER TABLE directory_groups ADD COLUMN sort_key TEXT NOT NULL DEFAULT '';
    CREATE INDEX users_in_order ON users (sort_key, id);
    CREATE INDEX directory_groups_in_order ON directory_groups (sort_key, id);
",
];

const SQLITE_GUARD: &str = "CREATE TRIGGER IF NOT EXISTS audit_trail_only_grows BEFORE UPDATE ON audit_trail
    BEGIN SELECT RAISE(ABORT, 'the audit trail only grows'); END;";

const GUARDING: i64 = 0x7374_6f72_655f_6175;

const POSTGRES_GUARD: &str = "DO $$ BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_proc WHERE proname = 'audit_trail_only_grows'
        AND pronamespace = current_schema()::regnamespace) THEN
        CREATE FUNCTION audit_trail_only_grows() RETURNS trigger LANGUAGE plpgsql
        AS $f$ BEGIN RAISE EXCEPTION 'the audit trail only grows'; END $f$;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_trigger WHERE tgname = 'audit_trail_only_grows'
        AND tgrelid = 'audit_trail'::regclass) THEN
        CREATE TRIGGER audit_trail_only_grows BEFORE UPDATE ON audit_trail
        FOR EACH ROW EXECUTE FUNCTION audit_trail_only_grows();
    END IF;
END $$;";

fn guarded_on_postgres(conn: &mut dyn database::Conn) -> database::Result<()> {
    conn.batch(&format!("SELECT pg_advisory_xact_lock({GUARDING})"))?;
    conn.batch(POSTGRES_GUARD)
}

const ORDERED: [&str; 4] = ["connections", "applications", "factory_findings", "items"];

const APPLICATION_COLUMN: &str = "ALTER TABLE audit_trail ADD COLUMN application TEXT";

const APPLICATION_COLUMN_ON_POSTGRES: &str = "ALTER TABLE audit_trail ADD COLUMN IF NOT EXISTS application TEXT";

fn audit_application(conn: &mut dyn database::Conn) -> database::Result<()> {
    let held: Option<i64> =
        conn.one("SELECT COUNT(*) FROM pragma_table_info('audit_trail') WHERE name = 'application'", &[])?;
    if held.unwrap_or(0) == 0 { conn.batch(APPLICATION_COLUMN) } else { Ok(()) }
}

pub fn migrate(database: &Database) -> database::Result<()> {
    database.migrate("store_schema", MIGRATIONS)?;
    database.write(crate::directory_pages::fold_what_was_written_before)?;
    if database.dialect() != Dialect::Sqlite {
        database.write(|conn| conn.batch(APPLICATION_COLUMN_ON_POSTGRES))?;
        return database.write(guarded_on_postgres);
    }
    database.write(audit_application)?;
    database.write(|conn| conn.batch(SQLITE_GUARD))?;
    database.write(|conn| {
        for table in ORDERED {
            conn.execute(&format!("UPDATE {table} SET seq = rowid WHERE seq = 0"), &[])?;
        }
        Ok(())
    })
}

pub fn next_seq(table: &str) -> String {
    format!("(SELECT COALESCE(MAX(seq), 0) + 1 FROM {table})")
}

#[cfg(test)]
mod tests {
    use database::Database;
    use domain::principal::UserId;

    use super::MIGRATIONS;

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
    ];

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

    #[test]
    fn people_and_nested_teams_become_people_and_flat_groups_with_their_direct_members() {
        let database = Database::sqlite_in_memory().expect("database");
        let at = MIGRATIONS.iter().position(|step| step.contains("CREATE TABLE directory_groups")).expect("groups step");
        database.migrate("store_schema", &MIGRATIONS[..at]).expect("older schema");
        database
            .write(|conn| {
                conn.batch(
                    "INSERT INTO users (id, email, name, created, seen) VALUES ('u-1', 'ana@example.com', 'Ana', 1, 1);
                     INSERT INTO teams (id, name) VALUES ('eng', 'Engenharia');
                     INSERT INTO teams (id, name, parent) VALUES ('loja', 'Loja', 'eng');
                     INSERT INTO team_groups (team, member) VALUES ('eng', 'loja');
                     INSERT INTO team_members (team, \"user\", role) VALUES ('loja', 'u-1', 'lead');
                     INSERT INTO ownership (kind, id, owner) VALUES ('connection', 'c-1', 'team:loja');
                     INSERT INTO service_accounts (key, owner) VALUES ('service:workflow:x', 'team:loja');
                     INSERT INTO owner_grants (grantor, grantee) VALUES ('team:eng', 'team:loja');
                     INSERT INTO ai_rules (position, id, data) VALUES (0, 'r',
                       '{\"id\":\"r\",\"when\":[{\"field\":\"team\",\"values\":[\"loja\"]}],\"use\":[]}');",
                )
            })
            .expect("older rows");
        let store = crate::Store::with_database(database, 100).expect("migrated");
        let ana = store.user(&UserId("u-1".into())).expect("read").expect("kept");
        assert_eq!((ana.email.as_str(), ana.name.as_str()), ("ana@example.com", "Ana"));
        let names: Vec<String> = store.group_names().expect("groups").into_iter().map(|(_, name)| name).collect();
        assert_eq!(names, ["Engenharia", "Loja"]);
        let held = store.memberships_of(&UserId("u-1".into())).expect("held");
        assert_eq!(held.iter().map(|found| found.group.as_str()).collect::<Vec<_>>(), ["loja"], "only the direct group");
        assert_eq!(store.owner_of("connection", "c-1").expect("owner"), "group:loja");
        assert_eq!(store.service_owner("service:workflow:x").expect("service"), Some("group:loja".to_owned()));
        assert_eq!(store.grants_from("group:eng").expect("grants"), ["group:loja"]);
        let search = crate::directory_pages::Search { text: "ANA".into(), limit: 5, ..Default::default() };
        let within = crate::directory_pages::PeopleIn::Group("loja");
        assert_eq!(store.people_page(within, &search).expect("found").items.len(), 1, "older people are found too");
        let book = store.ai_routing(&domain::routing_rules::Upgrade::default()).expect("rules");
        assert_eq!(book.rules[0].when[0].field, "group");
    }
}
