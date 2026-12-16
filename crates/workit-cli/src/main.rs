use std::env;
use std::error::Error;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod client;
mod doctor;
mod markdown;
mod query;
mod tui;

use clap::{Parser, Subcommand};
use jiff::ZonedDateTime;
use query::Term;
use workit_protocol::Output;
use workit_server::{Action, Workit};
use workit_server::claude::Claude;
use workit_server::sandbox::{DESK_GUIDE, Programs};
use workit_server::store::Text;
use workit_core::document::{self, Reference};
use workit_core::{
    Actor, Agent, Program, Project, ProjectId, ProjectName, Relation, RelationKind, SandboxId, Status, Work, WorkId,
};

const SERVER: &str = "server";

const BIN: &str = env!("CARGO_BIN_NAME");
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
    Launch { id: WorkId },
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
    /// Print the Work, sandbox and session this command runs in, from inside a sandbox;
    /// in the Desk, that it is the Desk and how to use workit from it. A person's shell
    /// has no session
    Me,
    /// Print what a sandbox's screen shows. `workit show <id>` names a Work's sandboxes
    Peek { sandbox: String },
    /// Send a sandbox a message, pasted as one piece and sent with Enter: an agent reads it,
    /// a shell runs it as commands. Its first
    /// line, `# workit poke from <sender>`, names the sandbox that sends it, or `outside`
    /// for any process in no sandbox, so the agent can answer with a poke of its own.
    /// - reads the message from stdin
    Poke { sandbox: String, message: String },
    /// Print the full guide for humans and agents
    Tutorial,
    /// Check what workit needs from this machine, as the server sees it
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

/// A new Work's body: where it stands, what it is for, how to know it is
/// done, and what was decided and verified on the way.
const WORK: &str = include_str!("work.md");

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let serving = args == [SERVER];
    let outcome = home().and_then(|home| {
        if serving {
            serve(home).map(|()| 0)
        } else if args == [SERVER, "stop"] {
            let ran = workit_server::stop(&home)?;
            println!("{}", if ran { "the server stopped" } else { "no server runs" });
            Ok(0)
        } else if args.is_empty() {
            Ok(tui::run(&home)?)
        } else {
            Ok(client::run(&home, args)?)
        }
    });
    match outcome {
        Ok(code) => ExitCode::from(code),
        Err(error) if serving => {
            workit_server::log!("{error}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("{BIN}: {error}");
            ExitCode::FAILURE
        }
    }
}

/// workit's folder among the user's data.
fn home() -> Result<PathBuf, Box<dyn Error>> {
    let data = match env::var_os("XDG_DATA_HOME") {
        Some(data) if !data.is_empty() => PathBuf::from(data),
        _ => env::home_dir().ok_or("no home directory")?.join(".local/share"),
    };
    Ok(data.join("workit"))
}

/// Runs the server, which carries out every client's commands.
fn serve(home: PathBuf) -> Result<(), Box<dyn Error>> {
    let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let claude = env::home_dir().map(|home| Claude { home });
    let programs = Programs { shell: vec![shell], agent: vec!["claude".into(), "--permission-mode".into(), "auto".into()], claude };
    Ok(workit_server::serve(home, programs, answer)?)
}

/// Carries out one client's command inside the server.
fn answer(workit: &mut Workit, caller: Option<SandboxId>, run: workit_protocol::Command) -> Output {
    let mut output = Output::default();
    match Command::try_parse_from(std::iter::once(BIN.to_owned()).chain(run.args.clone())) {
        Err(error) => {
            let text = error.render().to_string().into_bytes();
            if error.use_stderr() { output.stderr = text } else { output.stdout = text }
            output.code = error.exit_code() as u8;
        }
        Ok(command) => {
            if let Err(error) = execute(command, workit, caller.as_ref(), &run, &mut output) {
                writeln!(output.stderr, "{BIN}: {error}").unwrap();
                output.code = 1;
            }
        }
    }
    output
}

fn execute(
    command: Command,
    workit: &mut Workit,
    caller: Option<&SandboxId>,
    run: &workit_protocol::Command,
    output: &mut Output,
) -> Result<(), Box<dyn Error>> {
    let out = &mut output.stdout;
    match command {
        Command::Project(ProjectCommand::Add { name, url }) => {
            let local = run.dir.join(&url);
            let url = if Path::new(&url).is_relative() && local.exists() { local.display().to_string() } else { url };
            let project = Project { name, url: url.as_str().into() };
            workit.request(Action::AddProject { id: ProjectId::new(), project })?;
        }
        Command::Project(ProjectCommand::List) => {
            let state = workit.load()?;
            let mut projects: Vec<&Project> = state.projects.values().collect();
            projects.sort_by_key(|project| &project.name);
            for project in projects {
                writeln!(out, "{}\t{}", project.name, project.url)?;
            }
        }
        Command::New { title, project } => {
            check_one_line(&title)?;
            let project = workit.load()?.project_named(&project).ok_or(format!("no project named {project}"))?;
            let id = WorkId::new();
            let text = Text { title, created: ZonedDateTime::now().date(), body: WORK.into() };
            workit.request(Action::CreateWork { id: id.clone(), work: Work::new(project), text })?;
            writeln!(out, "{id}")?;
        }
        Command::List { query } => {
            let (state, latest) = (workit.load()?, workit.latest()?);
            let project_of = |work: &Work| &state.projects[&work.project].name;
            let mut matching: Vec<(&WorkId, &Work)> =
                state.works.iter().filter(|(_, work)| query.iter().all(|term| term.matches(work, &state))).collect();
            matching.sort_by_key(|(id, work)| (project_of(work), work.status, latest[*id].created));
            for (id, work) in matching {
                writeln!(out, "{id}\t{}\t{}\t{}", project_of(work), work.status, latest[id].title)?;
            }
        }
        Command::Graph { id } => {
            for neighbor in workit.neighbors(&id)? {
                writeln!(out, "{}\t{}\t{}\t{}", neighbor.link.name(), neighbor.id, neighbor.status, neighbor.title)?;
            }
        }
        Command::Show { id, at: None } => {
            let state = workit.load()?;
            let (revision, text) = workit.text(&id)?;
            let now = markdown::Now::of(&state, &id, &workit.documents(&id)?);
            write!(out, "{}", markdown::render(revision, state.work(&id)?, &text, &state, Some(now)))?;
        }
        Command::Show { id, at: Some(at) } => {
            let versions = workit.versions(&id)?;
            let old = versions.iter().find(|version| version.revision == at).ok_or(format!("{id} has no revision {at}"))?;
            write!(out, "{}", markdown::render(at, &old.work, &old.text, &workit.load()?, None))?;
        }
        Command::History { id } => {
            let versions = workit.versions(&id)?;
            if versions.is_empty() {
                return Err(format!("no Work {id}").into());
            }
            for version in versions {
                let at = version.at.strftime("%Y-%m-%dT%H:%M:%SZ");
                writeln!(out, "{}\t{at}\t{}\t{}", version.revision, version.work.status, version.text.title)?;
            }
        }
        Command::Edit { id, status, project, title, blocked_by, derives_from, brief } => {
            let state = workit.load()?;
            let mut work = state.work(&id)?.clone();
            let (_, mut text) = workit.text(&id)?;
            if let Some(status) = status {
                work.status = status;
            }
            if let Some(name) = project {
                work.project = state.project_named(&name).ok_or(format!("no project named {name}"))?;
            }
            if let Some(title) = title {
                check_one_line(&title)?;
                text.title = title;
            }
            if let Some(ids) = blocked_by {
                set_relations(&mut work, RelationKind::BlockedBy, &ids, Relation::BlockedBy);
            }
            if let Some(ids) = derives_from {
                set_relations(&mut work, RelationKind::DerivesFrom, &ids, Relation::DerivesFrom);
            }
            if let Some(brief) = brief {
                text.body = match brief.as_str() {
                    "-" => String::from_utf8(run.stdin.clone().ok_or("pipe the brief into --brief -")?)?,
                    _ => brief,
                };
            }
            if work.status.is_finished() && !state.is_finished(&id) {
                workit.check_committed(&id)?;
            }
            workit.request(Action::Apply { actor: actor(caller), id, work, text })?;
        }
        Command::Launch { id } => {
            workit.launch(Agent::Work(id))?;
        }
        Command::Release { id } => {
            workit.release(id)?;
        }
        Command::Watch { id, url: Some(url) } => {
            writeln!(out, "{}", workit.watch(id, &url)?)?;
        }
        Command::Watch { id, url: None } => {
            let state = workit.load()?;
            state.work(&id)?;
            for (_, thread) in state.links.iter().filter(|(work, _)| *work == id) {
                match state.snapshots.get(thread) {
                    Some(seen) => {
                        let checks = seen.checks.map_or("-".into(), |checks| checks.to_string());
                        writeln!(out, "{thread}\t{}\t{checks}\t{}", seen.state, seen.title)?
                    }
                    None => writeln!(out, "{thread}\t-\t-\t(not looked at yet)")?,
                }
            }
        }
        Command::Unwatch { id, url } => {
            workit.unwatch(id, &url)?;
        }
        Command::Events { id } => {
            workit.load()?.work(&id)?;
            for seen in workit.changes(&id)? {
                writeln!(out, "{}\t{}\t{}", seen.at.strftime("%Y-%m-%dT%H:%M:%SZ"), seen.thread, seen.change)?;
            }
        }
        Command::Doc(DocCommand::List { id }) => {
            workit.load()?.work(&id)?;
            for document in workit.documents(&id)? {
                writeln!(out, "{}\t{}\t{}", document.name, document.text.len(), document.at.strftime("%Y-%m-%dT%H:%M:%SZ"))?;
            }
        }
        Command::Doc(DocCommand::Read { document }) => {
            let found = workit.documents(&document.work)?.into_iter().find(|kept| kept.name == document.name);
            write!(out, "{}", found.ok_or(format!("no document {document}"))?.text)?;
        }
        Command::Doc(DocCommand::Write { document }) => {
            let text = document::text(run.stdin.clone().ok_or("pipe the document into write")?)?;
            workit.request(Action::Document { actor: actor(caller), document, text: Some(text) })?;
        }
        Command::Doc(DocCommand::Delete { document }) => {
            workit.request(Action::Document { actor: actor(caller), document, text: None })?;
        }
        Command::Me => {
            let sandbox = caller.ok_or("not in a sandbox")?;
            let state = workit.load()?;
            let program = state.program_in(sandbox).ok_or(format!("sandbox {sandbox} is not open"))?;
            let session = match &program {
                Program::Agent(agent) => state.sessions.get(agent).map(ToString::to_string),
                Program::Shell(_) => None,
            };
            let session = session.unwrap_or("-".into());
            match program.work() {
                Some(work) => write!(out, "work\t{work}\nsandbox\t{sandbox}\nsession\t{session}\n")?,
                None => write!(out, "desk\nsandbox\t{sandbox}\nsession\t{session}\n\n{DESK_GUIDE}")?,
            }
        }
        Command::Peek { sandbox } => {
            let frame = workit.peek(&sandbox.as_str().into())?;
            frame.lines().iter().try_for_each(|line| writeln!(out, "{line}"))?;
        }
        Command::Poke { sandbox, message } => {
            let message = match message.as_str() {
                "-" => String::from_utf8(run.stdin.clone().ok_or("pipe the message into -")?)?,
                _ => message,
            };
            let sender = caller.map_or("outside".into(), ToString::to_string);
            workit.poke(&sandbox.as_str().into(), &format!("# workit poke from {sender}\n\n{message}"))?;
            workit_server::log!("{sender} poked {sandbox}");
        }
        Command::Tutorial => write!(out, "{TUTORIAL}")?,
        Command::Doctor => {
            for (problem, met) in doctor::examine() {
                match met {
                    true => writeln!(out, "✓ {}", problem.what)?,
                    false => writeln!(out, "✗ {} — {}", problem.what, problem.fix)?,
                }
            }
        }
    }
    Ok(())
}

fn actor(caller: Option<&SandboxId>) -> Actor {
    caller.map_or(Actor::Outside, |sandbox| Actor::Inside(sandbox.clone()))
}

fn check_one_line(title: &str) -> Result<(), Box<dyn Error>> {
    if title.contains('\n') {
        return Err("a title is one line".into());
    }
    Ok(())
}

/// Replaces the Work's relations of one kind with the comma-separated ids.
fn set_relations(work: &mut Work, kind: RelationKind, ids: &str, relation: fn(WorkId) -> Relation) {
    work.relations.retain(|existing| existing.kind() != kind);
    work.relations.extend(ids.split(',').filter(|id| !id.is_empty()).map(|id| relation(id.into())));
}
