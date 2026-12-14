//! Keeps the state in SQLite. Tables follow the core's state, constraints
//! hold what spec/work.qnt and spec/relations.qnt require of it, and each
//! `Write` puts or deletes one row.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::Error;
use workit_core::{
    Decision, Project, Refused, Relation, RelationKind, Session, SessionId, State, Status, Ticket, Url, WorkId, Works,
    Write,
};
use rusqlite::{Connection, Row, Transaction, TransactionBehavior, params};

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

    pub fn load(&self, limit: usize) -> Result<State, Error> {
        read(&self.connection, limit)
    }

    /// Decides one request on the state and writes the decision. Others
    /// wait until the request commits; a refused request, or one dropped
    /// before it commits, writes nothing.
    pub fn request(
        &mut self,
        limit: usize,
        decide: impl FnOnce(&State) -> Result<Decision, Refused>,
    ) -> Result<Pending<'_>, Error> {
        let transaction = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let decision = decide(&read(&transaction, limit)?)?;
        for row in &decision.writes {
            write(&transaction, row)?;
        }
        Ok(Pending { transaction, decision })
    }
}

/// A decision written but not yet committed.
pub struct Pending<'a> {
    transaction: Transaction<'a>,
    pub decision: Decision,
}

impl Pending<'_> {
    pub fn commit(self) -> Result<Decision, Error> {
        self.transaction.commit()?;
        Ok(self.decision)
    }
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
            title   TEXT NOT NULL,
            status  TEXT NOT NULL CHECK (status IN ({statuses})),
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

fn read(connection: &Connection, limit: usize) -> Result<State, Error> {
    let mut tickets: BTreeMap<WorkId, Ticket> =
        rows(connection, "SELECT id, project, title, status, created, body FROM works", |row| {
            Ok((parsed(row, 0)?, ticket(row)?))
        })?;
    let relations: Vec<(WorkId, Relation)> =
        rows(connection, "SELECT work, kind, target FROM relations", |row| Ok((parsed(row, 0)?, relation(row)?)))?;
    for (work, relation) in relations {
        tickets.get_mut(&work).ok_or_else(|| Error::Unreadable(work.to_string()))?.relations.insert(relation);
    }
    Ok(State {
        limit,
        projects: rows(connection, "SELECT id, name, url FROM projects", |row| {
            Ok((parsed(row, 0)?, Project { name: parsed(row, 1)?, url: text::<Url>(row, 2)? }))
        })?,
        works: Works::new(tickets),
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

fn ticket(row: &Row) -> Result<Ticket, Error> {
    let project: Option<String> = row.get(1)?;
    Ok(Ticket {
        project: project.map(|id| id.parse().map_err(|_| Error::Unreadable(id))).transpose()?,
        title: row.get(2)?,
        status: parsed(row, 3)?,
        created: parsed(row, 4)?,
        relations: BTreeSet::new(),
        body: row.get(5)?,
    })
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

fn write(transaction: &Transaction, row: &Write) -> Result<(), Error> {
    let one = |rows: usize| if rows == 1 { Ok(()) } else { Err(Error::Diverged(row.clone())) };
    let execute = |sql: &str, values: &[&str]| transaction.execute(sql, rusqlite::params_from_iter(values));
    match row {
        Write::PutProject(id, project) => one(execute(
            "INSERT INTO projects (id, name, url) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, url = excluded.url",
            &[&id.to_string(), &project.name.to_string(), &project.url.to_string()],
        )?),
        Write::PutWork(id, ticket) => {
            one(transaction.execute(
                "INSERT INTO works (id, project, title, status, created, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (id) DO UPDATE SET project = excluded.project, title = excluded.title,
                     status = excluded.status, created = excluded.created, body = excluded.body",
                ticket_params(*id, ticket),
            )?)?;
            transaction.execute("DELETE FROM relations WHERE work = ?1", [id.to_string()])?;
            insert_relations(transaction, *id, ticket)
        }
        Write::PutSession(id, session) => one(transaction.execute(
            "INSERT INTO sessions (id, work, awaiting_restore) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET work = excluded.work, awaiting_restore = excluded.awaiting_restore",
            params![id.to_string(), session.work.to_string(), session.awaiting_restore],
        )?),
        Write::PutWorkspace(work) => one(execute("INSERT INTO workspaces (work) VALUES (?1)", &[&work.to_string()])?),
        Write::DeleteWorkspace(work) => one(execute("DELETE FROM workspaces WHERE work = ?1", &[&work.to_string()])?),
        Write::PutSandbox(sandbox, work) => {
            one(execute("INSERT INTO sandboxes (id, work) VALUES (?1, ?2)", &[&sandbox.to_string(), &work.to_string()])?)
        }
        Write::DeleteSandbox(sandbox) => one(execute("DELETE FROM sandboxes WHERE id = ?1", &[&sandbox.to_string()])?),
        Write::PutRunning(session, sandbox) => one(execute(
            "INSERT INTO running (session, sandbox, work) SELECT ?1, id, work FROM sandboxes WHERE id = ?2",
            &[&session.to_string(), &sandbox.to_string()],
        )?),
        Write::DeleteRunning(session) => one(execute("DELETE FROM running WHERE session = ?1", &[&session.to_string()])?),
    }
}

fn ticket_params(id: WorkId, ticket: &Ticket) -> [Option<String>; 6] {
    [
        Some(id.to_string()),
        ticket.project.as_ref().map(ToString::to_string),
        Some(ticket.title.clone()),
        Some(ticket.status.to_string()),
        Some(ticket.created.to_string()),
        Some(ticket.body.clone()),
    ]
}

fn insert_relations(transaction: &Transaction, id: WorkId, ticket: &Ticket) -> Result<(), Error> {
    for relation in &ticket.relations {
        transaction.execute(
            "INSERT INTO relations (work, kind, target) VALUES (?1, ?2, ?3)",
            params![id.to_string(), relation.kind().to_string(), relation.target().to_string()],
        )?;
    }
    Ok(())
}
