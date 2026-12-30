//! The command line: what each command asks the server, and how it prints
//! the answer.

use std::env;
use std::error::Error;
use std::io::{self, Write};
use std::iter;
use std::path::Path;

use clap::{Parser, Subcommand};
use jiff::Timestamp;
use workit_agent::{Accounts, Harness};
use workit_core::document::Reference;
use workit_core::{Account, ProjectName, SandboxId, Status, WorkId, Workspace};
use workit_protocol::{Ask, Edit, Link, Place, Project, Reply};
use workit_server::sandbox::DESK_GUIDE;

use crate::client::{self, piped, unexpected};
use crate::query::Term;
use crate::{BIN, account, markdown};

const TUTORIAL: &str = include_str!("tutorial.md");

#[derive(Parser)]
#[command(name = BIN, after_help = rules())]
enum Command {
    /// Manage the repositories Works belong to
    #[command(subcommand)]
    Project(ProjectCommand),
    /// Create a Work and print its id
    New {
        title: String,
        #[arg(long)]
        project: ProjectName,
    },
    /// Print matching Works, one per line: id, project, status, title
    List {
        /// Every term must match; a term matches any of its comma-separated values.
        /// e.g. `status:queued,processing project:flashinfer-ai/flashinfer`,
        /// `blocked:no` for Works none of whose blockers is unfinished
        query: Vec<Term>,
    },
    /// Print every relation touching a Work, one per line: relation, id, status, title.
    /// Each line reads as "this Work <relation> <id>"
    Graph { id: WorkId },
    /// Print a Work: its fields, then its brief
    Show {
        id: WorkId,
        /// Print the Work as revision N left it
        #[arg(long, value_name = "N")]
        at: Option<u32>,
    },
    /// List a Work's revisions: revision, time, status and title
    History { id: WorkId },
    /// Set the given fields of a Work, keeping the rest; each edit adds a revision.
    /// Finishing a Work (done or closed) deletes its workspace once no sandbox is open in
    /// it, so it is refused while the workspace has uncommitted changes; commit them, or
    /// drop them with git, first
    Edit {
        id: WorkId,
        #[arg(long)]
        status: Option<Status>,
        #[arg(long)]
        project: Option<ProjectName>,
        #[arg(long)]
        title: Option<String>,
        /// The Works this one waits for, comma-separated; "" for none
        #[arg(long, value_name = "IDS")]
        blocked_by: Option<String>,
        /// The Works this one came from, comma-separated; "" for none
        #[arg(long, value_name = "IDS")]
        derives_from: Option<String>,
        /// The brief; - reads it from stdin
        #[arg(long)]
        brief: Option<String>,
    },
    /// Delegate a Work: run its agent in a sandbox of its own, resuming its conversation.
    /// The agent keeps running; interact with it from the TUI
    Launch {
        id: WorkId,
        /// The account to start its conversation on, by its name; `claude` if not
        /// given. An agent stays on the account it started on
        #[arg(long)]
        account: Option<Account>,
    },
    /// Sign in to an account, again if you did before. `claude` and `codex` are the accounts
    /// those programs use outside workit; a new one is added under the name you give it, and
    /// shares its harness's settings but no conversations
    #[command(allow_missing_positional = true)]
    Login {
        /// claude or codex, for a new account
        harness: Option<Harness>,
        /// The account's name
        account: Account,
    },
    /// Free the disk of a Work that is not finished: its folder is deleted and opening it
    /// again resumes from its branch, and a person's shell in it ends. Refused while its agent
    /// runs, or while it has uncommitted changes
    Release { id: WorkId },
    /// Watch an issue or a pull request on GitHub or GitLab for a Work, and print its thread;
    /// with no URL, print what the Work watches: thread, state, checks, title. A pull request
    /// made from the Work's branch, or from a fork's branch of that name, is watched without
    /// asking. The server looks every minute while the Work is unfinished
    Watch { id: WorkId, url: Option<String> },
    /// Stop watching an issue or a pull request for a Work
    Unwatch { id: WorkId, url: String },
    /// Print what changed on the threads a Work watches, oldest first: time, thread, change.
    /// A change is `state <from> <to>`, `comments <added>` or `checks <from> <to>`
    Events { id: WorkId },
    /// Keep small text files with a Work, outside its branch: a report, or what reproduces a
    /// finding. Others point to one as <id>/<name>. They are written as the brief is, and
    /// stay once the Work is done
    #[command(subcommand)]
    Doc(DocCommand),
    /// Print the Work, sandbox, account and session this command runs in, from inside a sandbox;
    /// in the Desk, that it is the Desk and how to use workit from it. A person's shell
    /// has no account and no session
    Me,
    /// Print what a sandbox's screen shows. `workit show <id>` names a Work's sandboxes
    Peek { sandbox: SandboxId },
    /// Send a sandbox a message, pasted as one piece and sent with Enter: an agent reads it,
    /// a shell runs it as commands. Its first
    /// line, `# workit poke from <sender>`, names the sandbox that sends it, or `outside`
    /// for any process in no sandbox, so the agent can answer with a poke of its own.
    /// - reads the message from stdin
    Poke { sandbox: SandboxId, message: String },
    /// Print the full guide for humans and agents
    Tutorial,
    /// Check what workit needs from this machine, as the server sees it, and who is signed
    /// in to each account
    Doctor,
}

#[derive(Subcommand)]
enum ProjectCommand {
    /// Clone a git repository, from a URL or a local path, as a project
    Add { name: ProjectName, url: String },
    /// Print the projects, one per line: name, url
    List,
}

#[derive(Subcommand)]
enum DocCommand {
    /// Print a Work's documents, one per line: name, bytes, time written
    List { id: WorkId },
    /// Print a document
    Read {
        #[arg(value_name = "ID/NAME")]
        document: Reference,
    },
    /// Put what is piped in as the document, in place of what it held. A document is UTF-8
    /// text of at most 128 KiB, and a Work keeps at most 32. A name is letters, digits,
    /// '.', '-' and '_'
    Write {
        #[arg(value_name = "ID/NAME")]
        document: Reference,
    },
    /// Remove a document
    Delete {
        #[arg(value_name = "ID/NAME")]
        document: Reference,
    },
}

fn rules() -> String {
    format!(
        "Change a Work with `{BIN} edit <id> --<field> <value>`; `{BIN} history <id>` and\n\
         `{BIN} show <id> --at <N>` show what it was before.\n\
         status is one of: {}\n\
         workit keeps its database, clones and workspaces in $XDG_DATA_HOME/workit\n\
         (~/.local/share/workit).\n\
         A server starts on the first command; `{BIN} server stop` ends it, and its\n\
         agents run again when the next one starts.\n\
         Run `{BIN} tutorial` for the full guide.",
        Status::ALL.map(|status| status.to_string()).join(", "),
    )
}

/// The answer's content, if it is of the kind the question has.
macro_rules! answer {
    ($kind:path, $reply:expr) => {
        match $reply {
            $kind(content) => content,
            other => return Err(unexpected(other).into()),
        }
    };
}

/// Carries out the command line and returns its exit code.
pub fn run(home: &Path, accounts: &Accounts, args: Vec<String>) -> Result<u8, Box<dyn Error>> {
    match Command::try_parse_from(iter::once(BIN.to_owned()).chain(args)) {
        Ok(command) => {
            let mut out = Vec::new();
            execute(command, accounts, |ask| client::ask(home, ask), &mut out)?;
            io::stdout().write_all(&out)?;
            Ok(0)
        }
        Err(error) => {
            let text = error.render().to_string();
            if error.use_stderr() { eprint!("{text}") } else { print!("{text}") }
            Ok(error.exit_code() as u8)
        }
    }
}

fn execute(command: Command, accounts: &Accounts, ask: impl FnOnce(Ask) -> io::Result<Reply>, out: &mut Vec<u8>) -> Result<(), Box<dyn Error>> {
    match command {
        Command::Project(ProjectCommand::Add { name, url }) => {
            done(ask(Ask::AddProject(Project { name: name.to_string(), url: absolute(url)? }))?)?;
        }
        Command::Project(ProjectCommand::List) => {
            for project in answer!(Reply::Projects, ask(Ask::Projects)?) {
                writeln!(out, "{}\t{}", project.name, project.url)?;
            }
        }
        Command::New { title, project } => {
            writeln!(out, "{}", answer!(Reply::Created, ask(Ask::New { title, project: project.to_string() })?))?;
        }
        Command::List { query } => {
            let works = answer!(Reply::Works, ask(Ask::Works)?);
            for work in works.iter().filter(|work| query.iter().all(|term| term.matches(work))) {
                writeln!(out, "{}\t{}\t{}\t{}", work.id, work.project, work.status, work.title)?;
            }
        }
        Command::Graph { id } => {
            for neighbor in answer!(Reply::Neighbors, ask(Ask::Neighbors { work: id })?) {
                writeln!(out, "{}\t{}\t{}\t{}", relation(neighbor.link), neighbor.id, neighbor.status, neighbor.title)?;
            }
        }
        Command::Show { id, at } => {
            let work = answer!(Reply::Work, ask(Ask::Show { work: id, at })?);
            write!(out, "{}", markdown::render(&work))?;
        }
        Command::History { id } => {
            for revision in answer!(Reply::Revisions, ask(Ask::Revisions { work: id })?) {
                writeln!(out, "{}\t{}\t{}\t{}", revision.number, time(revision.at), revision.status, revision.title)?;
            }
        }
        Command::Edit { id, status, project, title, blocked_by, derives_from, brief } => {
            let ids = |ids: String| ids.split(',').filter(|id| !id.is_empty()).map(WorkId::from).collect();
            let edit = Edit {
                status,
                project: project.map(|name| name.to_string()),
                title,
                blocked_by: blocked_by.map(ids),
                derives_from: derives_from.map(ids),
                brief: brief.map(|brief| given_or_piped(brief, "pipe the brief into --brief -")).transpose()?,
            };
            done(ask(Ask::Edit { work: id, edit: Box::new(edit) })?)?;
        }
        Command::Launch { id, account } => match ask(Ask::Launch { workspace: Workspace::Work(id), account })? {
            Reply::Opened { .. } => {}
            other => return Err(unexpected(other).into()),
        },
        Command::Login { harness, account } => account::login(accounts, harness, &account, out)?,
        Command::Release { id } => done(ask(Ask::Release { work: id })?)?,
        Command::Watch { id, url: Some(url) } => {
            writeln!(out, "{}", answer!(Reply::Watching, ask(Ask::Watch { work: id, url })?))?;
        }
        Command::Watch { id, url: None } => {
            let work = answer!(Reply::Work, ask(Ask::Show { work: id, at: None })?);
            for thread in work.now.into_iter().flat_map(|now| now.threads) {
                let state = thread.state.map_or("-".into(), |state| state.to_string());
                let checks = thread.checks.map_or("-".into(), |checks| checks.to_string());
                writeln!(out, "{}\t{state}\t{checks}\t{}", thread.url, thread.title.as_deref().unwrap_or("(not looked at yet)"))?;
            }
        }
        Command::Unwatch { id, url } => done(ask(Ask::Unwatch { work: id, url })?)?,
        Command::Events { id } => {
            for changed in answer!(Reply::Changes, ask(Ask::Changes { work: id })?) {
                writeln!(out, "{}\t{}\t{}", time(changed.at), changed.thread, changed.change)?;
            }
        }
        Command::Doc(DocCommand::List { id }) => {
            let work = answer!(Reply::Work, ask(Ask::Show { work: id, at: None })?);
            for document in work.now.into_iter().flat_map(|now| now.documents) {
                writeln!(out, "{}\t{}\t{}", document.name, document.bytes, time(document.at))?;
            }
        }
        Command::Doc(DocCommand::Read { document }) => {
            write!(out, "{}", answer!(Reply::Document, ask(Ask::Document(document))?))?;
        }
        Command::Doc(DocCommand::Write { document }) => {
            let text = piped()?.ok_or("pipe the document into write")?;
            done(ask(Ask::WriteDocument { document, text })?)?;
        }
        Command::Doc(DocCommand::Delete { document }) => {
            done(ask(Ask::DeleteDocument(document))?)?;
        }
        Command::Me => {
            let Place { sandbox, workspace, account, session } = answer!(Reply::Place, ask(Ask::Me)?);
            let account = account.map_or("-".into(), |account| account.to_string());
            let session = session.map_or("-".into(), |session| session.to_string());
            match workspace {
                Workspace::Work(work) => write!(out, "work\t{work}\nsandbox\t{sandbox}\naccount\t{account}\nsession\t{session}\n")?,
                Workspace::Desk => write!(out, "desk\nsandbox\t{sandbox}\naccount\t{account}\nsession\t{session}\n\n{DESK_GUIDE}")?,
            }
        }
        Command::Peek { sandbox } => {
            for line in answer!(Reply::Screen, ask(Ask::Peek { sandbox })?).lines() {
                writeln!(out, "{line}")?;
            }
        }
        Command::Poke { sandbox, message } => {
            let message = given_or_piped(message, "pipe the message into -")?;
            done(ask(Ask::Poke { sandbox, message })?)?;
        }
        Command::Tutorial => write!(out, "{TUTORIAL}")?,
        Command::Doctor => {
            for need in answer!(Reply::Needs, ask(Ask::Doctor)?) {
                match need.met {
                    true => writeln!(out, "✓ {}", need.what)?,
                    false => writeln!(out, "✗ {} — {}", need.what, need.fix)?,
                }
            }
            write!(out, "{}", account::report(accounts))?;
        }
    }
    Ok(())
}

fn done(reply: Reply) -> io::Result<()> {
    match reply {
        Reply::Done => Ok(()),
        other => Err(unexpected(other)),
    }
}

/// The text as given, or what is piped in where it is `-`.
fn given_or_piped(text: String, missing: &'static str) -> Result<String, Box<dyn Error>> {
    if text == "-" { Ok(String::from_utf8(piped()?.ok_or(missing)?)?) } else { Ok(text) }
}

/// The repository's address, a folder here by its whole path: the server
/// runs elsewhere.
fn absolute(url: String) -> io::Result<String> {
    let local = env::current_dir()?.join(&url);
    Ok(if Path::new(&url).is_relative() && local.exists() { local.display().to_string() } else { url })
}

fn relation(link: Link) -> &'static str {
    match link {
        Link::BlockedBy => "blocked-by",
        Link::Blocks => "blocks",
        Link::DerivesFrom => "derives-from",
        Link::DerivesInto => "derives-into",
    }
}

fn time(at: Timestamp) -> String {
    at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}
