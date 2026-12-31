//! Keeps the state in SQLite. Tables follow the core's state, each a `Row`
//! whose fields are its columns; constraints hold what spec/work.qnt and
//! spec/relations.qnt require of it, and a request writes only the rows its
//! action changed. Every change to a Work is kept as a version, its facts and
//! text whole, and never removed; the latest is its current text. The core
//! never reads texts, so a request reads none and writes only the version it
//! is given. What changed on a watched thread is kept like a version: added,
//! never removed. A Work's documents are kept as they were last written: a
//! request that writes one carries its text, and one the state drops is
//! deleted.

use std::collections::{BTreeMap, HashSet};
use std::hash::Hash;
use std::path::Path;

use crate::action::Record;
use crate::{Action, Error};
use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::{Connection, Transaction, TransactionBehavior};
use rusqlite_migration::{M, Migrations};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_rusqlite::{from_rows, to_params_named};
use workit_core::document::{Name, Reference};
use workit_core::inbox::{Inbox, Notice};
use workit_core::watch::{self, Change, Checks, Snapshot};
use workit_core::{AccountName, Agent, Program, Project, ProjectId, ProjectName, Refused, RelationKind, Sandbox, SandboxId, SessionId, State, Status, Url, Work, WorkId, Workspace};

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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    pub at: Timestamp,
    pub thread: Url,
    pub change: Change,
}

/// A Work's document as it was last written.
#[derive(Debug, Clone, PartialEq, Deserialize)]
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
    M::up(include_str!("migrations/4-agents.sql")),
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
        let latest: Vec<(WorkId, String, Date, Timestamp)> = rows(
            &self.connection,
            "SELECT work, title, created, at FROM versions AS v
             WHERE revision = (SELECT MAX(revision) FROM versions WHERE work = v.work)",
            [],
        )?;
        Ok(latest.into_iter().map(|(work, title, created, changed)| (work, Latest { title, created, changed })).collect())
    }

    /// The ids of the Works that say every word of the query, in any case:
    /// in their id, project, current title and body, or a watched thread's URL.
    pub fn search(&self, query: &str) -> Result<Vec<WorkId>, Error> {
        let words = serde_json::json!(query.split_whitespace().collect::<Vec<_>>());
        rows(
            &self.connection,
            "WITH said AS MATERIALIZED (
                 SELECT v.work, lower(concat_ws(char(10), v.work, projects.name, v.title, v.body,
                     (SELECT group_concat(thread, char(10)) FROM links WHERE work = v.work))) AS text
                 FROM versions AS v JOIN works ON works.id = v.work JOIN projects ON projects.id = works.project
                 WHERE v.revision = (SELECT MAX(revision) FROM versions WHERE work = v.work))
             SELECT work FROM said
             WHERE NOT EXISTS (SELECT 1 FROM json_each(?1) WHERE instr(text, lower(value)) = 0)",
            [words.to_string()],
        )
    }

    /// Every version of the Work, oldest first.
    pub fn versions(&self, id: &WorkId) -> Result<Vec<Version>, Error> {
        let kept: Vec<VersionRow> = rows(&self.connection, "SELECT * FROM versions WHERE work = ?1 ORDER BY revision", [id.to_string()])?;
        let relations: Vec<VersionRelationRow> = rows(&self.connection, "SELECT * FROM version_relations WHERE work = ?1", [id.to_string()])?;
        let version = |row: VersionRow| {
            let related = relations.iter().filter(|relation| relation.revision == row.revision);
            Version {
                revision: row.revision,
                at: row.at,
                work: Work { status: row.status, relations: related.map(|row| row.kind.to(row.target.clone())).collect(), ..Work::new(row.project) },
                text: Text { title: row.title, created: row.created, body: row.body },
            }
        };
        Ok(kept.into_iter().map(version).collect())
    }

    /// The Work's documents, by name.
    pub fn documents(&self, id: &WorkId) -> Result<Vec<Document>, Error> {
        rows(&self.connection, "SELECT name, at, body AS text FROM documents WHERE work = ?1 ORDER BY name", [id.to_string()])
    }

    /// Whether the Work whose agent runs in the sandbox has news for a person.
    pub fn has_news(&self, sandbox: &SandboxId) -> Result<bool, Error> {
        let around: Vec<Workspace> =
            rows(&self.connection, "SELECT workspace FROM sandboxes WHERE id = ?1 AND session IS NOT NULL", [sandbox.to_string()])?;
        let works: Vec<WorkId> = rows(&self.connection, "SELECT work FROM inbox", [])?;
        Ok(works.iter().any(|work| around.contains(&work.workspace())))
    }

    /// What changed on the threads the Work watches, oldest first.
    pub fn changes(&self, id: &WorkId) -> Result<Vec<Seen>, Error> {
        rows(
            &self.connection,
            "SELECT c.at, c.thread, c.change FROM changes AS c JOIN links AS l ON l.thread = c.thread
             WHERE l.work = ?1 ORDER BY c.at, c.rowid",
            [id.to_string()],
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
            Record::Changes(thread, changes) => add_changes(&transaction, &thread, changes)?,
            Record::Document(document, text) => write_document(&transaction, document, text)?,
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

// ---- rows ----

/// A table that keeps a part of the state, each field its column.
trait Row: Serialize + DeserializeOwned + Eq + Hash {
    const TABLE: &'static str;

    /// The rows that keep the state.
    fn of(state: &State) -> Vec<Self>;
}

macro_rules! rows_of_the_state {
    ($($table:literal $row:ident { $($column:ident: $type:ty),* } = |$state:ident| $rows:expr;)*) => {
        $(
            #[derive(PartialEq, Eq, Hash, Serialize, Deserialize)]
            struct $row { $($column: $type),* }

            impl Row for $row {
                const TABLE: &'static str = $table;

                fn of($state: &State) -> Vec<$row> {
                    $rows.collect()
                }
            }
        )*
    };
}

rows_of_the_state! {
    "projects" ProjectRow { id: ProjectId, name: ProjectName, url: Url } =
        |state| state.projects.iter().map(|(id, project)| ProjectRow { id: id.clone(), name: project.name.clone(), url: project.url.clone() });

    "works" WorkRow { id: WorkId, project: ProjectId, status: Status } =
        |state| state.works.iter().map(|(id, work)| WorkRow { id: id.clone(), project: work.project.clone(), status: work.status });

    "relations" RelationRow { work: WorkId, kind: RelationKind, target: WorkId } =
        |state| state.works.iter().flat_map(|(id, work)| {
            work.relations.iter().map(|relation| RelationRow { work: id.clone(), kind: relation.kind(), target: relation.target().clone() })
        });

    "open_workspaces" OpenRow { workspace: Workspace } =
        |state| state.open.iter().map(|workspace| OpenRow { workspace: workspace.clone() });

    "sandboxes" SandboxRow { id: SandboxId, workspace: Workspace, account: Option<AccountName>, session: Option<SessionId>, running: bool } =
        |state| state.sandboxes.iter().map(|(id, sandbox)| SandboxRow {
            id: id.clone(),
            workspace: sandbox.workspace.clone(),
            account: sandbox.agent().map(|agent| agent.account.clone()),
            session: sandbox.agent().map(|agent| agent.session.clone()),
            running: sandbox.is_running(),
        });

    "links" LinkRow { work: WorkId, thread: Url } =
        |state| state.links.iter().map(|(work, thread)| LinkRow { work: work.clone(), thread: thread.clone() });

    "snapshots" SnapshotRow { thread: Url, title: String, state: watch::State, updated: Timestamp, comments: u32, checks: Option<Checks> } =
        |state| state.snapshots.iter().map(|(thread, seen)| SnapshotRow {
            thread: thread.clone(),
            title: seen.title.clone(),
            state: seen.state,
            updated: seen.updated,
            comments: seen.comments,
            checks: seen.checks,
        });

    "inbox" NoticeRow { work: WorkId, updated: Timestamp, finished: bool } =
        |state| state.inbox.iter().map(|(work, notice)| NoticeRow { work: work.clone(), updated: notice.updated, finished: notice.finished });
}

/// What changed on a thread since a person checked the Work; the same can
/// change again, so rows repeat and keep the order they came in.
#[derive(Serialize, Deserialize)]
struct UpdateRow {
    work: WorkId,
    thread: Url,
    change: Change,
}

#[derive(Serialize, Deserialize)]
struct VersionRow {
    work: WorkId,
    revision: u32,
    at: Timestamp,
    status: Status,
    project: ProjectId,
    title: String,
    created: Date,
    body: String,
}

#[derive(Serialize, Deserialize)]
struct VersionRelationRow {
    work: WorkId,
    revision: u32,
    kind: RelationKind,
    target: WorkId,
}

#[derive(Serialize)]
struct DocumentRow {
    work: WorkId,
    name: Name,
    at: Timestamp,
    body: String,
}

// ---- reading ----

fn read(connection: &Connection) -> Result<State, Error> {
    let mut works: BTreeMap<WorkId, Work> =
        all(connection)?.into_iter().map(|WorkRow { id, project, status }| (id, Work { status, ..Work::new(project) })).collect();
    for RelationRow { work, kind, target } in all(connection)? {
        works.get_mut(&work).ok_or_else(|| Error::Diverged(format!("{work} is related to {target} but is no Work")))?.relations.insert(kind.to(target));
    }
    let sandbox = |SandboxRow { id, workspace, account, session, running }| {
        let agent = account.zip(session).map(|(account, session)| Agent { account, session, is_running: running });
        (id, Sandbox { workspace, program: agent.map_or(Program::Shell, Program::Agent) })
    };
    let snapshot = |SnapshotRow { thread, title, state, updated, comments, checks }| (thread, Snapshot { title, state, updated, comments, checks });
    Ok(State {
        projects: all(connection)?.into_iter().map(|ProjectRow { id, name, url }| (id, Project { name, url })).collect(),
        works,
        open: all(connection)?.into_iter().map(|OpenRow { workspace }| workspace).collect(),
        sandboxes: all(connection)?.into_iter().map(sandbox).collect(),
        links: all(connection)?.into_iter().map(|LinkRow { work, thread }| (work, thread)).collect(),
        snapshots: all(connection)?.into_iter().map(snapshot).collect(),
        inbox: inbox(connection)?,
        documents: rows::<Reference>(connection, "SELECT work, name FROM documents", [])?.into_iter().collect(),
    })
}

fn inbox(connection: &Connection) -> Result<Inbox, Error> {
    let notice = |NoticeRow { work, updated, finished }| (work, Notice { updated, finished, updates: Vec::new() });
    let mut inbox: Inbox = all(connection)?.into_iter().map(notice).collect();
    for UpdateRow { work, thread, change } in rows(connection, "SELECT * FROM inbox_updates ORDER BY rowid", [])? {
        inbox.get_mut(&work).ok_or_else(|| Error::Diverged(format!("{work} has updates but no news")))?.updates.push((thread, change));
    }
    Ok(inbox)
}

fn all<T: Row>(connection: &Connection) -> Result<Vec<T>, Error> {
    rows(connection, &format!("SELECT * FROM {}", T::TABLE), [])
}

fn rows<T: DeserializeOwned>(connection: &Connection, query: &str, values: impl rusqlite::Params) -> Result<Vec<T>, Error> {
    let mut statement = connection.prepare(query)?;
    let rows = from_rows(statement.query(values)?).collect::<Result<_, _>>()?;
    Ok(rows)
}

// ---- writing ----

/// Writes the rows that changed. The foreign keys are to hold once it
/// commits, not in between.
fn write(transaction: &Transaction, before: &State, after: &State) -> Result<(), Error> {
    transaction.pragma_update(None, "defer_foreign_keys", true)?;
    write_rows::<ProjectRow>(transaction, before, after)?;
    write_rows::<WorkRow>(transaction, before, after)?;
    write_rows::<RelationRow>(transaction, before, after)?;
    write_rows::<OpenRow>(transaction, before, after)?;
    write_rows::<SandboxRow>(transaction, before, after)?;
    write_rows::<LinkRow>(transaction, before, after)?;
    write_rows::<SnapshotRow>(transaction, before, after)?;
    write_rows::<NoticeRow>(transaction, before, after)?;
    for (work, _) in changed(&after.inbox, &before.inbox) {
        transaction.execute("DELETE FROM inbox_updates WHERE work = ?1", [work.to_string()])?;
    }
    for (work, notice) in changed(&before.inbox, &after.inbox) {
        for (thread, change) in notice.updates.iter().cloned() {
            insert(transaction, "inbox_updates", &UpdateRow { work: work.clone(), thread, change })?;
        }
    }
    for document in before.documents.difference(&after.documents) {
        delete(transaction, "documents", document)?;
    }
    Ok(())
}

fn write_rows<T: Row>(transaction: &Transaction, before: &State, after: &State) -> Result<(), Error> {
    let (was, is): (HashSet<T>, HashSet<T>) = (T::of(before).into_iter().collect(), T::of(after).into_iter().collect());
    was.difference(&is).try_for_each(|row| delete(transaction, T::TABLE, row))?;
    is.difference(&was).try_for_each(|row| insert(transaction, T::TABLE, row))
}

fn insert(transaction: &Transaction, table: &str, row: &impl Serialize) -> Result<(), Error> {
    let values = to_params_named(row)?;
    let named = values.to_slice();
    let names: Vec<&str> = named.iter().map(|(name, _)| *name).collect();
    let columns: Vec<&str> = names.iter().map(|name| &name[1..]).collect();
    transaction.execute(&format!("INSERT INTO {table} ({}) VALUES ({})", columns.join(", "), names.join(", ")), &*named)?;
    Ok(())
}

/// Deletes the one row that holds these values.
fn delete(transaction: &Transaction, table: &str, row: &impl Serialize) -> Result<(), Error> {
    let values = to_params_named(row)?;
    let named = values.to_slice();
    let same: Vec<String> = named.iter().map(|(name, _)| format!("{} IS {name}", &name[1..])).collect();
    let sql = format!("DELETE FROM {table} WHERE {}", same.join(" AND "));
    match transaction.execute(&sql, &*named)? {
        1 => Ok(()),
        rows => Err(Error::Diverged(format!("{sql} deleted {rows} rows"))),
    }
}

fn add_changes(transaction: &Transaction, thread: &Url, changes: Vec<Change>) -> Result<(), Error> {
    let at = Timestamp::now();
    changes.into_iter().try_for_each(|change| insert(transaction, "changes", &Seen { at, thread: thread.clone(), change }))
}

/// Puts the document's text in place of what it held.
fn write_document(transaction: &Transaction, Reference { work, name }: Reference, body: String) -> Result<(), Error> {
    transaction.execute("DELETE FROM documents WHERE work = ?1 AND name = ?2", [work.to_string(), name.to_string()])?;
    insert(transaction, "documents", &DocumentRow { work, name, at: Timestamp::now(), body })
}

/// The Work's current revision and text.
fn current_text(connection: &Connection, id: &WorkId) -> Result<(u32, Text), Error> {
    let current: Vec<VersionRow> = rows(connection, "SELECT * FROM versions WHERE work = ?1 ORDER BY revision DESC LIMIT 1", [id.to_string()])?;
    let VersionRow { revision, title, created, body, .. } = current.into_iter().next().ok_or(Refused(format!("no Work {id}")))?;
    Ok((revision, Text { title, created, body }))
}

/// Adds the next version of the Work: its facts as the action left them and
/// the text the request carries.
fn add_version(transaction: &Transaction, id: &WorkId, work: &Work, text: &Text) -> Result<(), Error> {
    let latest: Option<u32> =
        transaction.query_row("SELECT MAX(revision) FROM versions WHERE work = ?1", [id.to_string()], |row| row.get(0))?;
    let revision = latest.unwrap_or(0) + 1;
    let Text { title, created, body } = text.clone();
    let version = VersionRow { work: id.clone(), revision, at: Timestamp::now(), status: work.status, project: work.project.clone(), title, created, body };
    insert(transaction, "versions", &version)?;
    for relation in &work.relations {
        let related = VersionRelationRow { work: id.clone(), revision, kind: relation.kind(), target: relation.target().clone() };
        insert(transaction, "version_relations", &related)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use workit_core::desk;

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
    fn conversations_from_before_accounts_go_on_where_they_were_on_claude() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workit.db");
        let mut connection = Connection::open(&path).unwrap();
        Migrations::from_slice(&MIGRATIONS[..3]).to_latest(&mut connection).unwrap();
        connection
            .execute_batch(
                "INSERT INTO projects VALUES ('p', 'repo', 'url');
                 INSERT INTO works VALUES ('a', 'p', 'processing'), ('b', 'p', 'processing'), ('c', 'p', 'processing'), ('d', 'p', 'queued');
                 INSERT INTO sessions VALUES ('a', 's1'), ('b', 's2');
                 INSERT INTO workspaces VALUES ('a'), ('c');
                 INSERT INTO running VALUES ('a', 'x1');
                 INSERT INTO shells VALUES ('x2', 'c');
                 INSERT INTO desk VALUES (1, 's3', 'x3');",
            )
            .unwrap();
        drop(connection);

        let state = Store::open(&path).unwrap().load().unwrap();

        let [a, b, c] = ["a", "b", "c"].map(|id| WorkId::from(id).workspace());
        let held = |workspace: &Workspace, session: &str, is_running: bool| {
            let (id, agent) = state.agent_in(workspace).unwrap();
            assert_eq!(*agent, Agent { account: "claude".parse().unwrap(), session: session.into(), is_running });
            id.clone()
        };
        assert_eq!(held(&a, "s1", true), "x1");
        assert_eq!(held(&desk::workspace(), "s3", true), "x3");
        held(&b, "s2", false);
        assert_eq!(state.shells_in(&c).collect::<Vec<_>>(), [&SandboxId::from("x2")]);
        assert_eq!(state.sandboxes.len(), 4);
        assert_eq!(state.active().map(WorkId::as_str).collect::<Vec<_>>(), ["a", "c"]);
    }

    #[test]
    fn nothing_runs_in_a_workspace_that_is_not_open_nor_two_agents_share_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("workit.db")).unwrap();
        let add = |row: &str| store.connection.execute(&format!("INSERT INTO sandboxes (id, workspace, account, session, running) VALUES {row}"), []);
        add("('x1', 'desk', 'claude', 's1', 1)").unwrap();
        add("('x2', 'closed', 'claude', 's2', 0)").unwrap();
        for refused in ["('x', 'closed', NULL, NULL, 1)", "('x', 'desk', 'claude', 's', 0)", "('x', 'desk', NULL, NULL, 0)"] {
            assert!(add(refused).is_err(), "{refused}");
        }
        assert!(store.connection.execute("UPDATE sandboxes SET running = 1 WHERE id = 'x2'", []).is_err());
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
