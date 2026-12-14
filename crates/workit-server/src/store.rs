//! Keeps the state in SQLite. Tables follow the core's state, constraints
//! hold what spec/work.qnt and spec/relations.qnt require of it, and a
//! request writes only the rows its action changed. Works' texts sit beside
//! the state: the core never reads them, so a request reads none and writes
//! only the one it is given.

use std::collections::BTreeMap;
use std::path::Path;

use crate::Error;
use jiff::civil::Date;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use workit_core::{Project, Refused, Relation, RelationKind, Session, SessionId, State, Status, Url, Work, WorkId};

/// What people write in a Work.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub title: String,
    pub created: Date,
    pub body: String,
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

    pub fn text(&self, id: &WorkId) -> Result<Text, Error> {
        let found = self
            .connection
            .query_row("SELECT title, created, body FROM texts WHERE work = ?1", [id.to_string()], |row| {
                Ok((row.get(0)?, row.get::<_, String>(1)?, row.get(2)?))
            })
            .optional()?;
        let (title, created, body) = found.ok_or(Refused(format!("no Work {id}")))?;
        Ok(Text { title, created: created.parse().map_err(|_| Error::Unreadable(created))?, body })
    }

    /// Every Work's title and the day it was created.
    pub fn titles(&self) -> Result<BTreeMap<WorkId, (String, Date)>, Error> {
        rows(&self.connection, "SELECT work, title, created FROM texts", |row| {
            Ok((parsed(row, 0)?, (row.get(1)?, parsed(row, 2)?)))
        })
    }

    /// Runs an action on the state and writes what it changed, and the
    /// Work's text if it is given. Others wait until the request commits; a
    /// refused request, or one dropped before it commits, writes nothing.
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
            transaction.execute(
                "INSERT INTO texts (work, title, created, body) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (work) DO UPDATE SET title = excluded.title, created = excluded.created,
                     body = excluded.body",
                params![id.to_string(), text.title, text.created.to_string(), text.body],
            )?;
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

        CREATE TABLE IF NOT EXISTS texts (
            work    TEXT PRIMARY KEY REFERENCES works,
            title   TEXT NOT NULL,
            created TEXT NOT NULL,
            body    TEXT NOT NULL
        ) STRICT;

        CREATE TABLE IF NOT EXISTS relations (
            work   TEXT NOT NULL REFERENCES works,
            kind   TEXT NOT NULL CHECK (kind IN ({kinds})),
            target TEXT NOT NULL REFERENCES works,  -- allTargetsExist
            PRIMARY KEY (work, kind, target)
        ) STRICT;

        CREATE TABLE IF NOT EXISTS sessions (
            id               TEXT PRIMARY KEY,
            work             TEXT NOT NULL REFERENCES works,
            awaiting_restore INTEGER NOT NULL DEFAULT 0 CHECK (awaiting_restore IN (0, 1)),
            UNIQUE (id, work)
        ) STRICT;

        CREATE TABLE IF NOT EXISTS workspaces (
            work TEXT PRIMARY KEY REFERENCES works
        ) STRICT;

        CREATE TABLE IF NOT EXISTS sandboxes (
            id   TEXT PRIMARY KEY,
            work TEXT NOT NULL REFERENCES workspaces,  -- sandboxInsideWorkspace
            UNIQUE (id, work)
        ) STRICT;

        CREATE TABLE IF NOT EXISTS running (
            session TEXT PRIMARY KEY,
            sandbox TEXT NOT NULL UNIQUE,
            work    TEXT NOT NULL UNIQUE,  -- oneSessionPerWorkspace
            FOREIGN KEY (session, work) REFERENCES sessions (id, work),  -- runningIsRecorded
            FOREIGN KEY (sandbox, work) REFERENCES sandboxes (id, work)  -- sessionInsideSandbox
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
    Ok(State {
        projects: rows(connection, "SELECT id, name, url FROM projects", |row| {
            Ok((parsed(row, 0)?, Project { name: parsed(row, 1)?, url: text::<Url>(row, 2)? }))
        })?,
        works,
        sessions: rows(connection, "SELECT id, work, awaiting_restore FROM sessions", |row| {
            Ok((text::<SessionId>(row, 0)?, Session { work: parsed(row, 1)?, awaiting_restore: row.get(2)? }))
        })?,
        workspaces: rows(connection, "SELECT work FROM workspaces", |row| parsed(row, 0))?,
        sandboxes: rows(connection, "SELECT id, work FROM sandboxes", |row| Ok((text(row, 0)?, parsed(row, 1)?)))?,
        running: rows(connection, "SELECT session, sandbox FROM running", |row| Ok((text(row, 0)?, text(row, 1)?)))?,
    })
}

fn rows<C: FromIterator<T>, T>(
    connection: &Connection,
    query: &str,
    each: impl Fn(&Row) -> Result<T, Error>,
) -> Result<C, Error> {
    let mut statement = connection.prepare(query)?;
    let mut found = statement.query([])?;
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
        Some(RelationKind::DerivedFrom) => Ok(Relation::DerivedFrom(target)),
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

    for (session, _) in changed(&after.running, &before.running) {
        execute("DELETE FROM running WHERE session = ?1", &[&session.to_string()])?;
    }
    for (sandbox, _) in changed(&after.sandboxes, &before.sandboxes) {
        execute("DELETE FROM sandboxes WHERE id = ?1", &[&sandbox.to_string()])?;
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
    for (id, session) in changed(&before.sessions, &after.sessions) {
        transaction.execute(
            "INSERT INTO sessions (id, work, awaiting_restore) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET awaiting_restore = excluded.awaiting_restore",
            params![id.to_string(), session.work.to_string(), session.awaiting_restore],
        )?;
    }
    for work in after.workspaces.difference(&before.workspaces) {
        execute("INSERT INTO workspaces (work) VALUES (?1)", &[&work.to_string()])?;
    }
    for (sandbox, work) in changed(&before.sandboxes, &after.sandboxes) {
        execute("INSERT INTO sandboxes (id, work) VALUES (?1, ?2)", &[&sandbox.to_string(), &work.to_string()])?;
    }
    for (session, sandbox) in changed(&before.running, &after.running) {
        execute(
            "INSERT INTO running (session, sandbox, work) SELECT ?1, id, work FROM sandboxes WHERE id = ?2",
            &[&session.to_string(), &sandbox.to_string()],
        )?;
    }
    Ok(())
}
