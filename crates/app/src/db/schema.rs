const SESSIONS_AND_MEMORY: &str = "
CREATE TABLE sessions (
    session TEXT PRIMARY KEY NOT NULL,
    cwd TEXT NOT NULL,
    title TEXT,
    created INTEGER NOT NULL,
    updated INTEGER NOT NULL,
    status TEXT NOT NULL,
    archived INTEGER NOT NULL DEFAULT 0,
    unread INTEGER NOT NULL DEFAULT 0,
    tie INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX sessions_newest_first ON sessions (updated DESC, tie);
CREATE INDEX sessions_by_cwd ON sessions (cwd, updated DESC, tie);

CREATE TABLE memory_books (
    project TEXT PRIMARY KEY NOT NULL,
    next INTEGER NOT NULL DEFAULT 0,
    revision INTEGER NOT NULL DEFAULT 0,
    with_runs INTEGER NOT NULL DEFAULT 0,
    with_corrections INTEGER NOT NULL DEFAULT 0,
    with_cost_usd REAL NOT NULL DEFAULT 0,
    without_runs INTEGER NOT NULL DEFAULT 0,
    without_corrections INTEGER NOT NULL DEFAULT 0,
    without_cost_usd REAL NOT NULL DEFAULT 0,
    briefed INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE memories (
    project TEXT NOT NULL REFERENCES memory_books (project) ON DELETE CASCADE,
    id INTEGER NOT NULL,
    position INTEGER NOT NULL,
    forgotten_at INTEGER,
    kind TEXT NOT NULL,
    author TEXT NOT NULL,
    text TEXT NOT NULL,
    tags TEXT NOT NULL DEFAULT '[]',
    touches TEXT NOT NULL DEFAULT '[]',
    history TEXT NOT NULL DEFAULT '[]',
    created INTEGER NOT NULL,
    origin TEXT,
    uses INTEGER NOT NULL DEFAULT 0,
    last_used INTEGER NOT NULL DEFAULT 0,
    credit TEXT,
    PRIMARY KEY (project, id)
);

CREATE TABLE memory_undo_points (
    project TEXT PRIMARY KEY NOT NULL,
    book TEXT NOT NULL
);
";

const MEMORY_LINEAGE: &str = "ALTER TABLE memories ADD COLUMN lineage TEXT";

const MEMORY_OWNER: &str = "ALTER TABLE memories ADD COLUMN owner TEXT";

const MEMORY_GROUPS: &str = "
UPDATE memories SET owner = 'group:' || SUBSTR(owner, 6) WHERE owner LIKE 'team:%';
UPDATE memory_undo_points SET book = REPLACE(book, '\"owner\":\"team:', '\"owner\":\"group:');
";

const SHARED_STATE: &str = "
CREATE TABLE session_logs (
    session TEXT PRIMARY KEY NOT NULL,
    former TEXT UNIQUE,
    place TEXT NOT NULL,
    owner TEXT,
    application TEXT,
    last INTEGER NOT NULL DEFAULT 0,
    talk INTEGER NOT NULL DEFAULT 0,
    bytes INTEGER NOT NULL DEFAULT 0,
    updated INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX session_logs_by_owner ON session_logs (owner, application, updated DESC);

CREATE TABLE session_entries (
    session TEXT NOT NULL REFERENCES session_logs (session) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    kind TEXT NOT NULL,
    talk INTEGER NOT NULL,
    line TEXT NOT NULL,
    said TEXT,
    PRIMARY KEY (session, seq)
);
CREATE INDEX session_entries_by_talk ON session_entries (session, talk, seq);
CREATE INDEX session_entries_restarts ON session_entries (session, kind, seq);

CREATE TABLE session_checkpoints (
    session TEXT NOT NULL,
    position INTEGER NOT NULL,
    meta TEXT NOT NULL,
    dropped INTEGER NOT NULL DEFAULT 0,
    bytes INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (session, position)
);

CREATE TABLE session_contents (
    session TEXT NOT NULL,
    digest TEXT NOT NULL,
    body BLOB NOT NULL,
    PRIMARY KEY (session, digest)
);

CREATE TABLE kept_documents (
    kind TEXT NOT NULL,
    id TEXT NOT NULL,
    body TEXT NOT NULL,
    revision TEXT NOT NULL,
    PRIMARY KEY (kind, id)
);

CREATE TABLE sealed_secrets (
    name TEXT NOT NULL,
    seal TEXT NOT NULL,
    nonce TEXT NOT NULL,
    sealed TEXT NOT NULL,
    revision TEXT NOT NULL,
    PRIMARY KEY (name, seal)
);

CREATE TABLE tallies (
    name TEXT PRIMARY KEY NOT NULL,
    value INTEGER NOT NULL
);

CREATE TABLE agent_files (
    owner TEXT NOT NULL,
    agent TEXT NOT NULL,
    path TEXT NOT NULL,
    body BLOB NOT NULL,
    revision TEXT NOT NULL,
    PRIMARY KEY (owner, agent, path)
);

CREATE TABLE imported_files (
    name TEXT PRIMARY KEY NOT NULL,
    at INTEGER NOT NULL
);
";

const SAID_AND_LEARNED: &str = "
CREATE TABLE session_said (
    id TEXT PRIMARY KEY NOT NULL,
    session TEXT NOT NULL,
    seq INTEGER NOT NULL,
    wakeup INTEGER NOT NULL DEFAULT 0,
    text TEXT NOT NULL,
    due INTEGER NOT NULL DEFAULT 0,
    wakes INTEGER NOT NULL DEFAULT 1,
    tried INTEGER NOT NULL DEFAULT 0,
    again INTEGER NOT NULL DEFAULT 0,
    at INTEGER NOT NULL
);
CREATE INDEX session_said_by_session ON session_said (session, seq);

CREATE TABLE session_answers (
    session TEXT NOT NULL,
    id TEXT NOT NULL,
    body TEXT NOT NULL,
    at INTEGER NOT NULL,
    PRIMARY KEY (session, id)
);

CREATE TABLE learned_edits (
    session TEXT PRIMARY KEY NOT NULL,
    edits TEXT NOT NULL,
    reads TEXT NOT NULL,
    at INTEGER NOT NULL
);
";

const STORED_FILES: &str = "ALTER TABLE agent_files ADD COLUMN stored TEXT NOT NULL DEFAULT '';";

pub(super) const MIGRATIONS: &[&str] =
    &[SESSIONS_AND_MEMORY, MEMORY_LINEAGE, MEMORY_OWNER, MEMORY_GROUPS, SHARED_STATE, SAID_AND_LEARNED, STORED_FILES];

const READABLE_FROM: usize = 5;

pub(super) const STEPS: database::Steps<'static> = database::Steps { all: MIGRATIONS, readable_from: READABLE_FROM };

#[cfg(test)]
mod tests {
    use super::{MIGRATIONS, STEPS};

    const PUBLISHED: &[u64] = &[
        0x3952_518d_4f81_a884, 0x0f5b_9087_3602_8deb, 0xfe2c_403d_c259_e9fd, 0xc7c2_aca4_fed1_220d,
        0x6a9d_b803_3051_24a6, 0x5ab2_cffa_5b99_7020, 0x582f_8828_0911_2501,
    ];

    #[test]
    fn a_published_migration_is_never_edited() {
        let written: Vec<u64> = MIGRATIONS.iter().map(|migration| database::fingerprint(migration)).collect();
        assert_eq!(written, PUBLISHED, "add a migration at the end, with its fingerprint; the others stay as published");
    }

    #[test]
    fn a_step_that_does_more_than_add_is_declared_as_one_an_older_server_cannot_read() {
        assert!(STEPS.declared_right(), "set READABLE_FROM to the number of steps an instance must know");
    }
}
