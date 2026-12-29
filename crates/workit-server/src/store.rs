//! Keeps the state in SQLite. Tables follow the core's state, constraints
//! hold what spec/work.qnt and spec/relations.qnt require of it, and a
//! request writes only the rows its action changed. Every change to a Work
//! is kept as a version, its facts and text whole, and never removed; the
//! latest is its current text. The core never reads texts, so a request
//! reads none and writes only the version it is given. The Desk's
//! conversation and sandbox have a row of their own, apart from the Works'
//! whose keys must name a Work. What changed on a watched thread is kept like
//! a version: added, never removed. A Work's documents are kept as they were
//! last written: a request that writes one carries its text, and one the
//! state drops is deleted.

use std::collections::BTreeMap;
use std::path::Path;

use crate::action::Record;
use crate::{Action, Error};
use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use rusqlite_migration::{M, Migrations};
use workit_core::document::{Name, Reference};
use workit_core::inbox::{Inbox, Notice};
use workit_core::watch::{Change, Snapshot};
use workit_core::{Agent, Project, Refused, Relation, RelationKind, SandboxId, SessionId, State, Url, Work, WorkId};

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

/// Something that changed on a thread a Work watches.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub at: Timestamp,
    pub thread: Url,
    pub change: Change,
}

/// A Work's document as it was last written.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub name: Name,
    pub at: Timestamp,
    pub text: String,
}

/// A Work as one change left it.
#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub revision: u32,
    pub at: Timestamp,
    pub work: Work,
    pub text: Text,
}

/// Each change to the schema since the first, in order. A step once
/// released is never edited; a later one changes what it made.
const MIGRATIONS: &[M<'static>] = &[
    M::up(include_str!("migrations/1-schema.sql")),
    M::up(include_str!("migrations/2-documents.sql")),
    M::up(include_str!("migrations/3-inbox-news.sql")),
];

pub struct Store {
    connection: Connection,
}

/// Why the database could not be opened, without the SQL it ran.
fn reason(error: Error) -> String {
    let sql = match error {
        Error::Sql(error) | Error::Migration(rusqlite_migration::Error::RusqliteError { err: error, .. }) => error,
        error => return error.to_string(),
    };
    match sql {
        rusqlite::Error::SqlInputError { msg, .. } => msg,
        error => error.to_string(),
    }
}

impl Store {
    /// Opens the database at `path`, bringing its schema up to this build's
    /// first, after a copy of it as it was, `<path>.v<version>`. A database
    /// a later build migrated is refused.
    pub fn open(path: &Path) -> Result<Store, Error> {
        let connection = Self::migrated(path).map_err(|error| Error::Database(path.to_owned(), reason(error)))?;
        Ok(Store { connection })
    }

    fn migrated(path: &Path) -> Result<Connection, Error> {
        let mut connection = Connection::open(path)?;
        let version: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if (1..MIGRATIONS.len()).contains(&(version as usize)) {
            connection.execute("VACUUM INTO ?1", [format!("{}.v{version}", path.display())])?;
        }
        connection.pragma_update(None, "foreign_keys", false)?;
        Migrations::from_slice(MIGRATIONS).to_latest(&mut connection)?;
        connection.pragma_update(None, "foreign_keys", true)?;
        Ok(connection)
    }

    pub fn load(&self) -> Result<State, Error> {
        read(&self.connection)
    }

    /// The Work's current revision and text.
    pub fn text(&self, id: &WorkId) -> Result<(u32, Text), Error> {
        current_text(&self.connection, id)
    }

    pub fn latest(&self) -> Result<BTreeMap<WorkId, Latest>, Error> {
        rows(
            &self.connection,
            "SELECT work, title, created, at FROM versions AS v
             WHERE revision = (SELECT MAX(revision) FROM versions WHERE work = v.work)",
            |row| Ok((parsed(row, 0)?, Latest { title: row.get(1)?, created: parsed(row, 2)?, changed: parsed(row, 3)? })),
        )
    }

    /// The ids of the Works that say every word of the query, in any case:
    /// in their id, project, current title and body, or a watched thread's URL.
    pub fn search(&self, query: &str) -> Result<Vec<String>, Error> {
        let words = serde_json::json!(query.split_whitespace().collect::<Vec<_>>());
        rows_with(
            &self.connection,
            "WITH said AS MATERIALIZED (
                 SELECT v.work, lower(concat_ws(char(10), v.work, projects.name, v.title, v.body,
                     (SELECT group_concat(thread, char(10)) FROM links WHERE work = v.work))) AS text
                 FROM versions AS v JOIN works ON works.id = v.work JOIN projects ON projects.id = works.project
                 WHERE v.revision = (SELECT MAX(revision) FROM versions WHERE work = v.work))
             SELECT work FROM said
             WHERE NOT EXISTS (SELECT 1 FROM json_each(?1) WHERE instr(text, lower(value)) = 0)",
            [words.to_string()],
            |row| Ok(row.get(0)?),
        )
    }

    /// Every version of the Work, oldest first.
    pub fn versions(&self, id: &WorkId) -> Result<Vec<Version>, Error> {
        let mut versions: Vec<Version> = rows_with(
            &self.connection,
            "SELECT revision, at, status, project, title, created, body FROM versions WHERE work = ?1 ORDER BY revision",
            [id.to_string()],
            |row| {
                Ok(Version {
                    revision: row.get(0)?,
                    at: parsed(row, 1)?,
                    work: Work { status: parsed(row, 2)?, ..Work::new(text(row, 3)?) },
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

    /// The Work's documents, by name.
    pub fn documents(&self, id: &WorkId) -> Result<Vec<Document>, Error> {
        rows_with(
            &self.connection,
            "SELECT name, at, body FROM documents WHERE work = ?1 ORDER BY name",
            [id.to_string()],
            |row| Ok(Document { name: parsed(row, 0)?, at: parsed(row, 1)?, text: row.get(2)? }),
        )
    }

    /// Whether the Work whose agent runs in the sandbox has news for a person.
    pub fn has_news(&self, sandbox: &SandboxId) -> Result<bool, Error> {
        let news = self.connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM inbox JOIN running ON running.work = inbox.work WHERE running.sandbox = ?1)",
            [sandbox.to_string()],
            |row| row.get(0),
        )?;
        Ok(news)
    }

    /// What changed on the threads the Work watches, oldest first.
    pub fn changes(&self, id: &WorkId) -> Result<Vec<Seen>, Error> {
        rows_with(
            &self.connection,
            "SELECT c.at, c.thread, c.change FROM changes AS c JOIN links AS l ON l.thread = c.thread
             WHERE l.work = ?1 ORDER BY c.at, c.rowid",
            [id.to_string()],
            |row| Ok(Seen { at: parsed(row, 0)?, thread: text(row, 1)?, change: parsed(row, 2)? }),
        )
    }

    /// Runs the action on the state and writes what it changed, and the
    /// changes it saw or a version of every Work it changed, keeping the
    /// text of one whose text it did not give. Others wait until the request
    /// commits; a refused request, or one dropped before it commits, writes
    /// nothing.
    pub fn request(&mut self, action: Action) -> Result<Pending<'_>, Error> {
        let transaction = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before = read(&transaction)?;
        let mut after = before.clone();
        let record = action.run(&mut after)?;
        write(&transaction, &before, &after)?;
        let mut revised = None;
        match record {
            Record::Nothing => {}
            Record::Version(id, text) => {
                add_version(&transaction, &id, &after.works[&id], &text)?;
                revised = Some(id);
            }
            Record::Changes(thread, changes) => add_changes(&transaction, &thread, &changes)?,
            Record::Document(document, text) => write_document(&transaction, &document, &text)?,
        }
        for (id, work) in changed(&before.works, &after.works).filter(|(id, _)| Some(*id) != revised.as_ref()) {
            add_version(&transaction, id, work, &current_text(&transaction, id)?.1)?;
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

// ---- reading ----

fn read(connection: &Connection) -> Result<State, Error> {
    let mut works: BTreeMap<WorkId, Work> = rows(connection, "SELECT id, project, status FROM works", |row| {
        let work = Work { status: parsed(row, 2)?, ..Work::new(text(row, 1)?) };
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
        links: rows(connection, "SELECT work, thread FROM links", |row| Ok((parsed(row, 0)?, text(row, 1)?)))?,
        snapshots: rows(connection, "SELECT thread, title, state, updated, comments, checks FROM snapshots", |row| {
            let checks: Option<String> = row.get(5)?;
            let checks = checks.map(|checks| checks.parse().map_err(|_| Error::Unreadable(checks))).transpose()?;
            let snapshot = Snapshot { title: row.get(1)?, state: parsed(row, 2)?, updated: parsed(row, 3)?, comments: row.get(4)?, checks };
            Ok((text(row, 0)?, snapshot))
        })?,
        inbox: inbox(connection)?,
        documents: rows(connection, "SELECT work, name FROM documents", |row| Ok(Reference { work: parsed(row, 0)?, name: parsed(row, 1)? }))?,
    })
}

fn inbox(connection: &Connection) -> Result<Inbox, Error> {
    let mut inbox: Inbox = rows(connection, "SELECT work, updated, finished FROM inbox", |row| {
        Ok((parsed(row, 0)?, Notice { updated: parsed(row, 1)?, finished: row.get(2)?, updates: Vec::new() }))
    })?;
    let updates: Vec<(WorkId, Url, Change)> = rows(connection, "SELECT work, thread, change FROM inbox_updates ORDER BY rowid", |row| {
        Ok((parsed(row, 0)?, text(row, 1)?, parsed(row, 2)?))
    })?;
    for (work, thread, change) in updates {
        inbox.get_mut(&work).ok_or_else(|| Error::Unreadable(work.to_string()))?.updates.push((thread, change));
    }
    Ok(inbox)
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
    for (work, thread) in before.links.difference(&after.links) {
        execute("DELETE FROM links WHERE work = ?1 AND thread = ?2", &[&work.to_string(), &thread.to_string()])?;
    }
    for work in before.inbox.keys().filter(|work| after.inbox.get(*work) != before.inbox.get(*work)) {
        transaction.execute("DELETE FROM inbox_updates WHERE work = ?1", [work.to_string()])?;
    }
    for work in before.inbox.keys().filter(|work| !after.inbox.contains_key(*work)) {
        execute("DELETE FROM inbox WHERE work = ?1", &[&work.to_string()])?;
    }
    for document in before.documents.difference(&after.documents) {
        execute("DELETE FROM documents WHERE work = ?1 AND name = ?2", &[&document.work.to_string(), &document.name.to_string()])?;
    }
    for thread in before.snapshots.keys().filter(|thread| !after.snapshots.contains_key(*thread)) {
        execute("DELETE FROM snapshots WHERE thread = ?1", &[&thread.to_string()])?;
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
            params![id.to_string(), work.project.to_string(), work.status.to_string()],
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
    for (work, thread) in after.links.difference(&before.links) {
        execute("INSERT INTO links (work, thread) VALUES (?1, ?2)", &[&work.to_string(), &thread.to_string()])?;
    }
    for (work, notice) in changed(&before.inbox, &after.inbox) {
        transaction.execute(
            "INSERT INTO inbox (work, updated, finished) VALUES (?1, ?2, ?3)
             ON CONFLICT (work) DO UPDATE SET updated = excluded.updated, finished = excluded.finished",
            params![work.to_string(), notice.updated.to_string(), notice.finished],
        )?;
        for (thread, change) in &notice.updates {
            execute("INSERT INTO inbox_updates (work, thread, change) VALUES (?1, ?2, ?3)", &[&work.to_string(), &thread.to_string(), &change.to_string()])?;
        }
    }
    for (thread, snapshot) in changed(&before.snapshots, &after.snapshots) {
        transaction.execute(
            "INSERT INTO snapshots (thread, title, state, updated, comments, checks) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (thread) DO UPDATE SET title = excluded.title, state = excluded.state,
                 updated = excluded.updated, comments = excluded.comments, checks = excluded.checks",
            params![
                thread.to_string(),
                snapshot.title,
                snapshot.state.to_string(),
                snapshot.updated.to_string(),
                snapshot.comments,
                snapshot.checks.map(|checks| checks.to_string()),
            ],
        )?;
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

fn add_changes(transaction: &Transaction, thread: &Url, changes: &[Change]) -> Result<(), Error> {
    let at = Timestamp::now().to_string();
    for change in changes {
        transaction.execute("INSERT INTO changes (thread, at, change) VALUES (?1, ?2, ?3)", params![thread.to_string(), at, change.to_string()])?;
    }
    Ok(())
}

/// Puts the document's text in place of what it held.
fn write_document(transaction: &Transaction, document: &Reference, text: &str) -> Result<(), Error> {
    transaction.execute(
        "INSERT INTO documents (work, name, at, body) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (work, name) DO UPDATE SET at = excluded.at, body = excluded.body",
        params![document.work.to_string(), document.name.to_string(), Timestamp::now().to_string(), text],
    )?;
    Ok(())
}

/// The Work's current revision and text.
fn current_text(connection: &Connection, id: &WorkId) -> Result<(u32, Text), Error> {
    let found = connection
        .query_row(
            "SELECT revision, title, created, body FROM versions WHERE work = ?1 ORDER BY revision DESC LIMIT 1",
            [id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get::<_, String>(2)?, row.get(3)?)),
        )
        .optional()?;
    let (revision, title, created, body) = found.ok_or(Refused(format!("no Work {id}")))?;
    Ok((revision, Text { title, created: created.parse().map_err(|_| Error::Unreadable(created))?, body }))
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
            work.project.to_string(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_migration_runs_on_an_empty_database() {
        Migrations::from_slice(MIGRATIONS).validate().unwrap();
    }

    #[test]
    fn what_waited_before_the_inbox_held_news_comes_through_as_news() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workit.db");
        let mut connection = Connection::open(&path).unwrap();
        Migrations::from_slice(&MIGRATIONS[..2]).to_latest(&mut connection).unwrap();
        connection.pragma_update(None, "foreign_keys", false).unwrap();
        connection
            .execute_batch(
                "INSERT INTO inbox VALUES ('a', 'respond', '2026-12-01T00:00:00Z', 1), ('b', 'ack', '2026-12-02T00:00:00Z', 0);
                 INSERT INTO inbox_updates VALUES ('b', 'https://github.com/o/r/pull/1', 'state open merged');",
            )
            .unwrap();
        drop(connection);

        let store = Store::open(&path).unwrap();
        let notices: Vec<(String, bool, usize)> =
            inbox(&store.connection).unwrap().into_iter().map(|(work, notice)| (work.to_string(), notice.finished, notice.updates.len())).collect();
        assert_eq!(notices, [("a".into(), false, 0), ("b".into(), true, 1)]);
    }

    #[test]
    fn a_database_a_later_build_migrated_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workit.db");
        drop(Store::open(&path).unwrap());
        Connection::open(&path).unwrap().pragma_update(None, "user_version", MIGRATIONS.len() as u32 + 1).unwrap();
        assert!(matches!(Store::open(&path), Err(Error::Database(..))));
    }

    #[test]
    fn a_database_from_before_the_migrations_is_refused_by_its_path_and_cause() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workit.db");
        Connection::open(&path).unwrap().execute("CREATE TABLE projects (name TEXT)", []).unwrap();
        let refused = Store::open(&path).err().unwrap().to_string();
        assert!(refused.starts_with(&format!("{} holds a database this workit cannot open: ", path.display())), "{refused}");
        assert!(refused.contains("already exists") && !refused.contains("CREATE TABLE"), "{refused}");
    }
}
