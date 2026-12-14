//! Keeps the server in SQLite. Tables follow the domain, constraints hold
//! what spec/work.qnt and spec/relations.qnt require of it, and every
//! domain `Change` is one statement.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::Error;
use crate::domain::{
    Change, Db, Host, Project, Refused, Relation, RelationKind, Server, SessionId, Status, Ticket, Url, WorkId, Works,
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

    pub fn load(&self, limit: usize) -> Result<Server, Error> {
        read(&self.connection, limit)
    }

    /// Handles one request and writes its changes. Others wait until the
    /// request commits; a refused request, or one dropped before it
    /// commits, writes nothing.
    pub fn request(
        &mut self,
        limit: usize,
        handle: impl FnOnce(&mut Server) -> Result<Vec<Change>, Refused>,
    ) -> Result<Pending<'_>, Error> {
        let transaction = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut server = read(&transaction, limit)?;
        let changes = handle(&mut server)?;
        for change in &changes {
            write(&transaction, change)?;
        }
        Ok(Pending { transaction, server, changes })
    }
}

/// A request written but not yet committed.
pub struct Pending<'a> {
    transaction: Transaction<'a>,
    pub server: Server,
    pub changes: Vec<Change>,
}

impl Pending<'_> {
    pub fn commit(self) -> Result<Vec<Change>, Error> {
        self.transaction.commit()?;
        Ok(self.changes)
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
                ON DELETE CASCADE
        ) STRICT;
        "
    )
}

// ---- reading ----

fn read(connection: &Connection, limit: usize) -> Result<Server, Error> {
    let mut tickets: BTreeMap<WorkId, Ticket> =
        rows(connection, "SELECT id, project, title, status, created, body FROM works", |row| {
            Ok((parsed(row, 0)?, ticket(row)?))
        })?;
    let relations: Vec<(WorkId, Relation)> =
        rows(connection, "SELECT work, kind, target FROM relations", |row| Ok((parsed(row, 0)?, relation(row)?)))?;
    for (work, relation) in relations {
        tickets.get_mut(&work).ok_or_else(|| Error::Unreadable(work.to_string()))?.relations.insert(relation);
    }

    let sessions: Vec<(SessionId, WorkId, bool)> =
        rows(connection, "SELECT id, work, awaiting_restore FROM sessions", |row| {
            Ok((text(row, 0)?, parsed(row, 1)?, row.get(2)?))
        })?;

    let db = Db {
        projects: rows(connection, "SELECT id, name, url FROM projects", |row| {
            Ok((parsed(row, 0)?, Project { name: parsed(row, 1)?, url: text::<Url>(row, 2)? }))
        })?,
        works: Works::new(tickets),
        sessions: sessions.iter().map(|(session, work, _)| (session.clone(), *work)).collect(),
        to_restore: sessions.iter().filter(|(.., awaiting)| *awaiting).map(|(session, ..)| session.clone()).collect(),
    };
    let host = Host {
        workspaces: rows(connection, "SELECT work FROM workspaces", |row| parsed(row, 0))?,
        sandboxes: rows(connection, "SELECT id, work FROM sandboxes", |row| Ok((text(row, 0)?, parsed(row, 1)?)))?,
        running: rows(connection, "SELECT session, sandbox FROM running", |row| Ok((text(row, 0)?, text(row, 1)?)))?,
    };
    Ok(Server::from_state(limit, db, host))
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

fn write(transaction: &Transaction, change: &Change) -> Result<(), Error> {
    let one = |rows: usize| if rows == 1 { Ok(()) } else { Err(Error::Diverged(change.clone())) };
    let execute = |sql: &str, values: &[&str]| transaction.execute(sql, rusqlite::params_from_iter(values));
    match change {
        Change::AddProject(id, project) => one(execute(
            "INSERT INTO projects (id, name, url) VALUES (?1, ?2, ?3)",
            &[&id.to_string(), &project.name.to_string(), &project.url.to_string()],
        )?),
        Change::RenameProject(id, name) => {
            one(execute("UPDATE projects SET name = ?2 WHERE id = ?1", &[&id.to_string(), &name.to_string()])?)
        }
        Change::CreateWork(id, ticket) => {
            transaction.execute(
                "INSERT INTO works (id, project, title, status, created, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                ticket_params(*id, ticket),
            )?;
            insert_relations(transaction, *id, ticket)
        }
        Change::SetTicket(id, ticket) => {
            one(transaction.execute(
                "UPDATE works SET project = ?2, title = ?3, status = ?4, created = ?5, body = ?6 WHERE id = ?1",
                ticket_params(*id, ticket),
            )?)?;
            transaction.execute("DELETE FROM relations WHERE work = ?1", [id.to_string()])?;
            insert_relations(transaction, *id, ticket)
        }
        Change::RecordSession(session, work) => {
            one(execute("INSERT INTO sessions (id, work) VALUES (?1, ?2)", &[&session.to_string(), &work.to_string()])?)
        }
        Change::AwaitRestore(session) => {
            one(execute("UPDATE sessions SET awaiting_restore = 1 WHERE id = ?1", &[&session.to_string()])?)
        }
        Change::StopAwaiting(session) => {
            one(execute("UPDATE sessions SET awaiting_restore = 0 WHERE id = ?1", &[&session.to_string()])?)
        }
        Change::CreateWorkspace(work) => one(execute("INSERT INTO workspaces (work) VALUES (?1)", &[&work.to_string()])?),
        Change::RemoveWorkspace(work) => one(execute("DELETE FROM workspaces WHERE work = ?1", &[&work.to_string()])?),
        Change::OpenSandbox(sandbox, work) => {
            one(execute("INSERT INTO sandboxes (id, work) VALUES (?1, ?2)", &[&sandbox.to_string(), &work.to_string()])?)
        }
        Change::CloseSandbox(sandbox) => one(execute("DELETE FROM sandboxes WHERE id = ?1", &[&sandbox.to_string()])?),
        Change::Run(session, sandbox) => one(execute(
            "INSERT INTO running (session, sandbox, work) SELECT ?1, id, work FROM sandboxes WHERE id = ?2",
            &[&session.to_string(), &sandbox.to_string()],
        )?),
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
