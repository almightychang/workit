//! Keeps the state in SQLite. Tables follow the core's state, constraints
//! hold what spec/work.qnt and spec/relations.qnt require of it, and a
//! request writes only the rows its action changed. Every change to a Work
//! is kept as a version, its facts and text whole, and never removed; the
//! latest is its current text. The core never reads texts, so a request
//! reads none and writes only the version it is given. The Desk's
//! conversation and sandbox have a row of their own, apart from the Works'
//! whose keys must name a Work.

use std::collections::BTreeMap;
use std::path::Path;

use crate::Error;
use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use workit_core::{Agent, Project, Refused, Relation, RelationKind, SandboxId, SessionId, State, Status, Url, Work, WorkId};

/// What people write in a Work.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub title: String,
    pub created: Date,
    pub body: String,
}

/// What the Work's latest version says of it.
pub struct Latest {
    pub title: String,
    pub created: Date,
    /// When the Work last changed.
    pub changed: Timestamp,
}

/// A Work as one change left it.
#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub revision: u32,
    pub at: Timestamp,
    pub work: Work,
    pub text: Text,
}

pub struct Store {
    connection: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Store, Error> {
        let connection = Connection::open(path)?;
        connection.pragma_update(None, "foreign_keys", true)?;
        connection.execute_batch(&schema())?;
        Ok(Store { connection })
    }

    pub fn load(&self) -> Result<State, Error> {
        read(&self.connection)
    }

    /// The Work's current revision and text.
    pub fn text(&self, id: &WorkId) -> Result<(u32, Text), Error> {
        let found = self
            .connection
            .query_row(
                "SELECT revision, title, created, body FROM versions WHERE work = ?1 ORDER BY revision DESC LIMIT 1",
                [id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get::<_, String>(2)?, row.get(3)?)),
            )
            .optional()?;
        let (revision, title, created, body) = found.ok_or(Refused(format!("no Work {id}")))?;
        Ok((revision, Text { title, created: created.parse().map_err(|_| Error::Unreadable(created))?, body }))
    }

    pub fn latest(&self) -> Result<BTreeMap<WorkId, Latest>, Error> {
        rows(
            &self.connection,
            "SELECT work, title, created, at FROM versions AS v
             WHERE revision = (SELECT MAX(revision) FROM versions WHERE work = v.work)",
            |row| Ok((parsed(row, 0)?, Latest { title: row.get(1)?, created: parsed(row, 2)?, changed: parsed(row, 3)? })),
        )
    }

    /// Every version of the Work, oldest first.
    pub fn versions(&self, id: &WorkId) -> Result<Vec<Version>, Error> {
        let mut versions: Vec<Version> = rows_with(
            &self.connection,
            "SELECT revision, at, status, project, title, created, body FROM versions WHERE work = ?1 ORDER BY revision",
            [id.to_string()],
            |row| {
                let project: Option<String> = row.get(3)?;
                Ok(Version {
                    revision: row.get(0)?,
                    at: parsed(row, 1)?,
                    work: Work { status: parsed(row, 2)?, project: project.map(|id| id.as_str().into()), ..Work::default() },
                    text: Text { title: row.get(4)?, created: parsed(row, 5)?, body: row.get(6)? },
                })
            },
        )?;
        let relations: Vec<(u32, Relation)> = rows_with(
            &self.connection,
            "SELECT revision, kind, target FROM version_relations WHERE work = ?1",
            [id.to_string()],
            |row| Ok((row.get(0)?, relation(row)?)),
        )?;
        for (revision, relation) in relations {
            versions[revision as usize - 1].work.relations.insert(relation);
        }
        Ok(versions)
    }

    /// Runs an action on the state and writes what it changed, and a new
    /// version of the Work whose text it is given. Others wait until the
    /// request commits; a refused request, or one dropped before it commits,
    /// writes nothing.
    pub fn request(
        &mut self,
        text: Option<(&WorkId, &Text)>,
        action: impl FnOnce(&mut State) -> Result<(), Refused>,
    ) -> Result<Pending<'_>, Error> {
        let transaction = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before = read(&transaction)?;
        let mut after = before.clone();
        action(&mut after)?;
        write(&transaction, &before, &after)?;
        if let Some((id, text)) = text {
            add_version(&transaction, id, &after.works[id], text)?;
        }
        Ok(Pending { transaction, before, after })
    }
}

/// A request written but not yet committed.
pub struct Pending<'a> {
    transaction: Transaction<'a>,
    pub before: State,
    pub after: State,
}

impl Pending<'_> {
    pub fn commit(self) -> Result<(), Error> {
        Ok(self.transaction.commit()?)
    }
}

/// The entries of `after` that are new or different from `before`; swapped,
/// the ones that are gone or different.
pub fn changed<'a, K: Ord, V: PartialEq>(
    before: &'a BTreeMap<K, V>,
    after: &'a BTreeMap<K, V>,
) -> impl Iterator<Item = (&'a K, &'a V)> {
    after.iter().filter(move |(key, value)| before.get(key) != Some(value))
}

fn schema() -> String {
    let statuses = Status::ALL.map(|status| format!("'{status}'")).join(", ");
    let kinds = RelationKind::ALL.map(|kind| format!("'{kind}'")).join(", ");
    format!(
        "
        CREATE TABLE IF NOT EXISTS projects (
            id   TEXT PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            url  TEXT NOT NULL
        ) STRICT;

        CREATE TABLE IF NOT EXISTS works (
            id      TEXT PRIMARY KEY,
            project TEXT REFERENCES projects,  -- projectsAreKnown
            status  TEXT NOT NULL CHECK (status IN ({statuses}))
        ) STRICT;

        CREATE TABLE IF NOT EXISTS versions (
            work     TEXT NOT NULL REFERENCES works,
            revision INTEGER NOT NULL CHECK (revision > 0),
            at       TEXT NOT NULL,
            status   TEXT NOT NULL CHECK (status IN ({statuses})),
            project  TEXT REFERENCES projects,
            title    TEXT NOT NULL,
            created  TEXT NOT NULL,
            body     TEXT NOT NULL,
            PRIMARY KEY (work, revision)
        ) STRICT;

        CREATE TABLE IF NOT EXISTS version_relations (
            work     TEXT NOT NULL,
            revision INTEGER NOT NULL,
            kind     TEXT NOT NULL CHECK (kind IN ({kinds})),
            target   TEXT NOT NULL,
            PRIMARY KEY (work, revision, kind, target),
            FOREIGN KEY (work, revision) REFERENCES versions
        ) STRICT;

        CREATE TABLE IF NOT EXISTS relations (
            work   TEXT NOT NULL REFERENCES works,
            kind   TEXT NOT NULL CHECK (kind IN ({kinds})),
            target TEXT NOT NULL REFERENCES works,  -- allTargetsExist
            PRIMARY KEY (work, kind, target)
        ) STRICT;

        CREATE TABLE IF NOT EXISTS sessions (
            work TEXT PRIMARY KEY REFERENCES works,
            id   TEXT NOT NULL UNIQUE  -- sessionsAreTheirOwn
        ) STRICT;

        CREATE TABLE IF NOT EXISTS workspaces (
            work TEXT PRIMARY KEY REFERENCES works
        ) STRICT;

        CREATE TABLE IF NOT EXISTS running (
            work    TEXT PRIMARY KEY REFERENCES sessions,  -- runningIsRecorded
            sandbox TEXT NOT NULL UNIQUE,
            FOREIGN KEY (work) REFERENCES workspaces  -- sandboxInsideWorkspace
        ) STRICT;

        CREATE TABLE IF NOT EXISTS shells (
            sandbox TEXT PRIMARY KEY,
            work    TEXT NOT NULL REFERENCES workspaces  -- sandboxInsideWorkspace
        ) STRICT;

        CREATE TABLE IF NOT EXISTS desk (
            one     INTEGER PRIMARY KEY CHECK (one = 1),
            session TEXT NOT NULL,  -- runningIsRecorded
            sandbox TEXT
        ) STRICT;
        "
    )
}

// ---- reading ----

fn read(connection: &Connection) -> Result<State, Error> {
    let mut works: BTreeMap<WorkId, Work> = rows(connection, "SELECT id, project, status FROM works", |row| {
        let project: Option<String> = row.get(1)?;
        let work = Work { status: parsed(row, 2)?, project: project.map(|id| id.as_str().into()), ..Work::default() };
        Ok((parsed(row, 0)?, work))
    })?;
    let relations: Vec<(WorkId, Relation)> =
        rows(connection, "SELECT work, kind, target FROM relations", |row| Ok((parsed(row, 0)?, relation(row)?)))?;
    for (id, relation) in relations {
        works.get_mut(&id).ok_or_else(|| Error::Unreadable(id.to_string()))?.relations.insert(relation);
    }
    let desk: Option<(SessionId, Option<SandboxId>)> = rows::<Vec<_>, _>(connection, "SELECT session, sandbox FROM desk", |row| {
        let sandbox: Option<String> = row.get(1)?;
        Ok((text(row, 0)?, sandbox.map(|id| id.as_str().into())))
    })?
    .pop();
    let mut sessions: BTreeMap<Agent, SessionId> =
        rows(connection, "SELECT work, id FROM sessions", |row| Ok((Agent::Work(parsed(row, 0)?), text(row, 1)?)))?;
    let mut running: BTreeMap<Agent, SandboxId> =
        rows(connection, "SELECT work, sandbox FROM running", |row| Ok((Agent::Work(parsed(row, 0)?), text(row, 1)?)))?;
    if let Some((session, sandbox)) = desk {
        sessions.insert(Agent::Desk, session);
        running.extend(sandbox.map(|sandbox| (Agent::Desk, sandbox)));
    }
    Ok(State {
        projects: rows(connection, "SELECT id, name, url FROM projects", |row| {
            Ok((parsed(row, 0)?, Project { name: parsed(row, 1)?, url: text::<Url>(row, 2)? }))
        })?,
        works,
        sessions,
        workspaces: rows(connection, "SELECT work FROM workspaces", |row| parsed(row, 0))?,
        running,
        shells: rows(connection, "SELECT sandbox, work FROM shells", |row| Ok((text(row, 0)?, parsed(row, 1)?)))?,
    })
}

fn rows<C: FromIterator<T>, T>(
    connection: &Connection,
    query: &str,
    each: impl Fn(&Row) -> Result<T, Error>,
) -> Result<C, Error> {
    rows_with(connection, query, [], each)
}

fn rows_with<C: FromIterator<T>, T>(
    connection: &Connection,
    query: &str,
    values: impl rusqlite::Params,
    each: impl Fn(&Row) -> Result<T, Error>,
) -> Result<C, Error> {
    let mut statement = connection.prepare(query)?;
    let mut found = statement.query(values)?;
    let mut items = Vec::new();
    while let Some(row) = found.next()? {
        items.push(each(row)?);
    }
    Ok(items.into_iter().collect())
}

fn parsed<T: std::str::FromStr>(row: &Row, column: usize) -> Result<T, Error> {
    let stored: String = row.get(column)?;
    stored.parse().map_err(|_| Error::Unreadable(stored))
}

fn text<T: for<'a> From<&'a str>>(row: &Row, column: usize) -> Result<T, Error> {
    Ok(T::from(row.get::<_, String>(column)?.as_str()))
}

fn relation(row: &Row) -> Result<Relation, Error> {
    let kind: String = row.get(1)?;
    let target = parsed(row, 2)?;
    match RelationKind::ALL.into_iter().find(|known| known.to_string() == kind) {
        Some(RelationKind::BlockedBy) => Ok(Relation::BlockedBy(target)),
        Some(RelationKind::DerivesFrom) => Ok(Relation::DerivesFrom(target)),
        None => Err(Error::Unreadable(kind)),
    }
}

// ---- writing ----

/// Deletes children before their parents and puts parents before their
/// children, so the foreign keys hold after every statement. Projects, Works
/// and sessions are never deleted.
fn write(transaction: &Transaction, before: &State, after: &State) -> Result<(), Error> {
    let one = |rows: usize, what: String| if rows == 1 { Ok(()) } else { Err(Error::Diverged(what)) };
    let execute = |sql: &str, values: &[&str]| -> Result<(), Error> {
        let rows = transaction.execute(sql, rusqlite::params_from_iter(values))?;
        one(rows, format!("{sql} {values:?}"))
    };

    for (work, _) in works_of(changed(&after.running, &before.running)) {
        execute("DELETE FROM running WHERE work = ?1", &[&work.to_string()])?;
    }
    for (sandbox, _) in changed(&after.shells, &before.shells) {
        execute("DELETE FROM shells WHERE sandbox = ?1", &[&sandbox.to_string()])?;
    }
    for work in before.workspaces.difference(&after.workspaces) {
        execute("DELETE FROM workspaces WHERE work = ?1", &[&work.to_string()])?;
    }

    for (id, project) in changed(&before.projects, &after.projects) {
        execute(
            "INSERT INTO projects (id, name, url) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, url = excluded.url",
            &[&id.to_string(), &project.name.to_string(), &project.url.to_string()],
        )?;
    }
    let works: Vec<_> = changed(&before.works, &after.works).collect();
    for (id, work) in &works {
        transaction.execute(
            "INSERT INTO works (id, project, status) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET project = excluded.project, status = excluded.status",
            params![id.to_string(), work.project.as_ref().map(ToString::to_string), work.status.to_string()],
        )?;
    }
    for (id, work) in &works {
        transaction.execute("DELETE FROM relations WHERE work = ?1", [id.to_string()])?;
        for relation in &work.relations {
            transaction.execute(
                "INSERT INTO relations (work, kind, target) VALUES (?1, ?2, ?3)",
                params![id.to_string(), relation.kind().to_string(), relation.target().to_string()],
            )?;
        }
    }
    for (work, id) in works_of(changed(&before.sessions, &after.sessions)) {
        execute("INSERT INTO sessions (work, id) VALUES (?1, ?2)", &[&work.to_string(), &id.to_string()])?;
    }
    for work in after.workspaces.difference(&before.workspaces) {
        execute("INSERT INTO workspaces (work) VALUES (?1)", &[&work.to_string()])?;
    }
    for (work, sandbox) in works_of(changed(&before.running, &after.running)) {
        execute("INSERT INTO running (work, sandbox) VALUES (?1, ?2)", &[&work.to_string(), &sandbox.to_string()])?;
    }
    for (sandbox, work) in changed(&before.shells, &after.shells) {
        execute("INSERT INTO shells (sandbox, work) VALUES (?1, ?2)", &[&sandbox.to_string(), &work.to_string()])?;
    }
    let desk = |state: &State| (state.sessions.get(&Agent::Desk).cloned(), state.running.get(&Agent::Desk).cloned());
    if desk(before) != desk(after)
        && let (Some(session), sandbox) = desk(after)
    {
        transaction.execute(
            "INSERT INTO desk (one, session, sandbox) VALUES (1, ?1, ?2)
             ON CONFLICT (one) DO UPDATE SET session = excluded.session, sandbox = excluded.sandbox",
            params![session.to_string(), sandbox.as_ref().map(ToString::to_string)],
        )?;
    }
    Ok(())
}

/// The Works' entries of an agent's map; the Desk's row is written apart.
fn works_of<'a, V: 'a>(entries: impl Iterator<Item = (&'a Agent, &'a V)>) -> impl Iterator<Item = (&'a WorkId, &'a V)> {
    entries.filter_map(|(agent, value)| match agent {
        Agent::Work(id) => Some((id, value)),
        Agent::Desk => None,
    })
}

/// Adds the next version of the Work: its facts as the action left them and
/// the text the request carries.
fn add_version(transaction: &Transaction, id: &WorkId, work: &Work, text: &Text) -> Result<(), Error> {
    let latest: Option<u32> =
        transaction.query_row("SELECT MAX(revision) FROM versions WHERE work = ?1", [id.to_string()], |row| row.get(0))?;
    let revision = latest.unwrap_or(0) + 1;
    transaction.execute(
        "INSERT INTO versions (work, revision, at, status, project, title, created, body)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id.to_string(),
            revision,
            Timestamp::now().to_string(),
            work.status.to_string(),
            work.project.as_ref().map(ToString::to_string),
            text.title,
            text.created.to_string(),
            text.body,
        ],
    )?;
    for relation in &work.relations {
        transaction.execute(
            "INSERT INTO version_relations (work, revision, kind, target) VALUES (?1, ?2, ?3, ?4)",
            params![id.to_string(), revision, relation.kind().to_string(), relation.target().to_string()],
        )?;
    }
    Ok(())
}
