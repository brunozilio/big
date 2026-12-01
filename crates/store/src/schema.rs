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
    "
    CREATE TABLE person_terms (
        term TEXT NOT NULL,
        sort_key TEXT NOT NULL,
        id TEXT NOT NULL,
        PRIMARY KEY (term, sort_key, id)
    ) WITHOUT ROWID;
    CREATE INDEX person_terms_by_id ON person_terms (id);
    CREATE TABLE group_terms (
        term TEXT NOT NULL,
        sort_key TEXT NOT NULL,
        id TEXT NOT NULL,
        PRIMARY KEY (term, sort_key, id)
    ) WITHOUT ROWID;
    CREATE INDEX group_terms_by_id ON group_terms (id);
    UPDATE users SET search = '';
    UPDATE directory_groups SET sort_key = '';
",
    "
    CREATE TABLE kept_events (
        connection TEXT NOT NULL,
        id TEXT NOT NULL,
        kind TEXT NOT NULL,
        event TEXT NOT NULL,
        at INTEGER NOT NULL,
        PRIMARY KEY (connection, id)
    ) WITHOUT ROWID;
    CREATE INDEX kept_events_by_kind ON kept_events (kind, at);
    CREATE INDEX kept_events_by_at ON kept_events (at);
",
    "
    CREATE TABLE routines (
        id TEXT NOT NULL,
        version INTEGER NOT NULL,
        owner TEXT NOT NULL,
        status TEXT NOT NULL,
        reason TEXT,
        data TEXT NOT NULL,
        at INTEGER NOT NULL,
        PRIMARY KEY (id, version)
    );
    CREATE INDEX routines_by_owner ON routines (owner, id);
    CREATE INDEX routines_by_status ON routines (status);
",
    "
    DROP TABLE relay_devices;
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
    DROP TABLE routines;
",
    "
    CREATE TABLE auth_devices (
        id TEXT PRIMARY KEY,
        token TEXT NOT NULL UNIQUE,
        \"user\" TEXT NOT NULL,
        kind TEXT NOT NULL,
        name TEXT NOT NULL,
        created INTEGER NOT NULL,
        used INTEGER NOT NULL,
        expires INTEGER NOT NULL
    );
    CREATE INDEX auth_devices_by_user ON auth_devices (\"user\");
    CREATE TABLE auth_device_requests (
        secret TEXT PRIMARY KEY,
        code TEXT UNIQUE,
        kind TEXT NOT NULL,
        name TEXT NOT NULL,
        state TEXT NOT NULL,
        \"user\" TEXT,
        created INTEGER NOT NULL,
        expires INTEGER NOT NULL
    );
",
    "
    CREATE TABLE session_exposures (
        session TEXT PRIMARY KEY,
        at INTEGER NOT NULL
    );
    CREATE TABLE session_reads (
        session TEXT NOT NULL,
        mark TEXT NOT NULL,
        read TEXT NOT NULL,
        at INTEGER NOT NULL,
        PRIMARY KEY (session, mark)
    );
    CREATE TABLE server_tokens (
        token TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        expires INTEGER NOT NULL
    );
",
    "
    CREATE TABLE pending_notices (
        topic TEXT NOT NULL,
        subject TEXT NOT NULL,
        item TEXT NOT NULL,
        data TEXT NOT NULL,
        tries INTEGER NOT NULL,
        at INTEGER NOT NULL,
        seq INTEGER NOT NULL,
        PRIMARY KEY (topic, subject)
    );
    CREATE TABLE item_links (
        workflow TEXT NOT NULL,
        member TEXT NOT NULL,
        item TEXT NOT NULL,
        PRIMARY KEY (workflow, member)
    );
    CREATE TABLE spend_holds (
        id TEXT PRIMARY KEY,
        agent TEXT NOT NULL,
        application TEXT NOT NULL,
        owner TEXT NOT NULL,
        agent_micros INTEGER NOT NULL,
        application_micros INTEGER NOT NULL,
        owner_micros INTEGER NOT NULL,
        claim TEXT NOT NULL,
        holder TEXT NOT NULL,
        epoch INTEGER NOT NULL
    );
",
    "
    CREATE TABLE server_rows (
        kind TEXT NOT NULL,
        id TEXT NOT NULL,
        holder TEXT NOT NULL,
        body TEXT NOT NULL,
        until INTEGER NOT NULL,
        PRIMARY KEY (kind, id)
    );
    CREATE INDEX server_rows_by_holder ON server_rows (holder);
",
    "
    CREATE TABLE messages (
        id TEXT PRIMARY KEY,
        sender TEXT NOT NULL,
        sender_title TEXT NOT NULL,
        target TEXT NOT NULL,
        text TEXT NOT NULL,
        reply_to TEXT,
        exposure TEXT NOT NULL,
        person TEXT,
        state TEXT NOT NULL,
        holder TEXT NOT NULL,
        held_until INTEGER NOT NULL,
        at INTEGER NOT NULL,
        expires INTEGER NOT NULL,
        seq INTEGER NOT NULL
    );
    CREATE INDEX messages_by_target ON messages (target, state);
    CREATE INDEX messages_by_sender ON messages (sender, target);
    CREATE TABLE message_marks (
        address TEXT PRIMARY KEY,
        heard INTEGER NOT NULL,
        wakes INTEGER NOT NULL,
        since INTEGER NOT NULL
    );
    CREATE TABLE message_blocks (
        one TEXT NOT NULL,
        other TEXT NOT NULL,
        person TEXT NOT NULL,
        at INTEGER NOT NULL,
        PRIMARY KEY (one, other)
    );
",
    "
    CREATE TABLE work_places (
        place TEXT PRIMARY KEY,
        owner TEXT NOT NULL,
        item TEXT NOT NULL,
        number INTEGER NOT NULL,
        epoch INTEGER NOT NULL,
        disk TEXT NOT NULL,
        at INTEGER NOT NULL,
        data TEXT NOT NULL
    );
    CREATE INDEX work_places_by_item ON work_places (item);
    CREATE TABLE repository_sources (
        id TEXT PRIMARY KEY,
        remote TEXT NOT NULL,
        resources INTEGER NOT NULL
    );
",
    "
    DROP TABLE git_tokens;
    CREATE TABLE git_lends (
        hash TEXT PRIMARY KEY,
        owner TEXT NOT NULL,
        connection TEXT NOT NULL,
        expires INTEGER NOT NULL
    );
    CREATE INDEX git_lends_by_connection ON git_lends (connection);
    CREATE INDEX git_lends_by_owner ON git_lends (owner);
    CREATE TABLE sources_by_owner (
        owner TEXT NOT NULL,
        id TEXT NOT NULL,
        remote TEXT NOT NULL,
        resources INTEGER NOT NULL,
        PRIMARY KEY (owner, id)
    );
",
    "
    DROP TABLE message_blocks;
",
    "
    CREATE TABLE conversation_marks (
        conversation TEXT NOT NULL,
        \"user\" TEXT NOT NULL,
        pinned INTEGER NOT NULL,
        muted INTEGER NOT NULL,
        read_at INTEGER NOT NULL,
        PRIMARY KEY (conversation, \"user\")
    );
",
    "
    ALTER TABLE directory_groups ADD COLUMN logo_tag TEXT;
    ALTER TABLE directory_groups ADD COLUMN logo TEXT;
",
];

const READABLE_FROM: usize = 42;

pub(crate) const STEPS: database::Steps<'static> = database::Steps { all: MIGRATIONS, readable_from: READABLE_FROM };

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
    database.migrate_steps("store_schema", STEPS)?;
    database.write(crate::directory_pages::fold_what_was_written_before)?;
    database.write(crate::work_places::sources_take_their_owner)?;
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
#[path = "schema_tests.rs"]
mod tests;
