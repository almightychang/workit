use std::env;
use std::error::Error;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod client;
mod markdown;
mod query;
mod tui;

use clap::{Parser, Subcommand};
use jiff::ZonedDateTime;
use query::Term;
use workit_protocol::Output;
use workit_server::Workit;
use workit_server::claude::Claude;
use workit_server::sandbox::{DESK_GUIDE, Programs};
use workit_server::store::Text;
use workit_core::{
    Actor, Project, ProjectId, ProjectName, Relation, RelationKind, SandboxId, State, Status, Work, WorkId, project, work,
    workspace,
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
        project: Option<ProjectName>,
    },
    /// Print matching Works, one per line: id, project, status, title
    List {
        /// Every term must match; a term matches any of its comma-separated values.
        /// e.g. `status:to-do,in-progress project:flashinfer-ai/flashinfer`, `project:_` for none,
        /// `blocked:no` for Works none of whose blockers is unfinished
        query: Vec<Term>,
    },
    /// Print every relation touching a Work, one per line: relation, id, status, title.
    /// Each line reads as "this Work <relation> <id>"
    Graph { id: WorkId },
    /// Print a Work's ticket as text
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
    /// it, so it is refused while the workspace has uncommitted changes, unless --force
    /// drops them
    Edit {
        id: WorkId,
        #[arg(long)]
        status: Option<Status>,
        /// The project's name; "" for none
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        title: Option<String>,
        /// The Works this one waits for, comma-separated; "" for none
        #[arg(long, value_name = "IDS")]
        blocked_by: Option<String>,
        /// The Works this one came from, comma-separated; "" for none
        #[arg(long, value_name = "IDS")]
        derives_from: Option<String>,
        /// The body; - reads it from stdin
        #[arg(long)]
        body: Option<String>,
        #[arg(long)]
        force: bool,
    },
    /// Delegate a Work: run its agent in a sandbox of its own, resuming its conversation.
    /// The agent keeps running; attach to it from the TUI
    Launch { id: WorkId },
    /// Free the disk of a Work that is not finished: its folder is deleted and opening it
    /// again resumes from its branch. Refused while a sandbox is open in it, or while it has
    /// uncommitted changes, unless --force drops them
    Release {
        id: WorkId,
        #[arg(long)]
        force: bool,
    },
    /// Print the Work, sandbox and session this command runs in, from inside a sandbox;
    /// in the Desk, that it is the Desk and how to use workit from it
    Me,
    /// Print what an agent's screen shows: a Work's agent by the Work's id, or `desk`
    Peek { agent: String },
    /// Send an agent a message, pasted as one piece and sent with Enter. Its first line,
    /// `# workit poke from <sender>`, names who sends it: a Work's id, `desk`, or `outside`
    /// for any process in no sandbox.
    /// - reads the message from stdin
    Poke { agent: String, message: String },
    /// Print the full guide for humans and agents
    Tutorial,
}

#[derive(Subcommand)]
enum ProjectCommand {
    /// Clone a git repository, from a URL or a local path, as a project
    Add { name: ProjectName, url: String },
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

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let outcome = home().and_then(|home| {
        if args == [SERVER] {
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
    for (folder, error) in workit.collect_garbage()? {
        writeln!(output.stderr, "{BIN}: could not remove {folder}: {error}")?;
    }
    let out = &mut output.stdout;
    match command {
        Command::Project(ProjectCommand::Add { name, url }) => {
            let local = run.dir.join(&url);
            let url = if Path::new(&url).is_relative() && local.exists() { local.display().to_string() } else { url };
            let project = Project { name, url: url.as_str().into() };
            workit.request(|state| project::add(state, ProjectId::new(), project))?;
        }
        Command::New { title, project } => {
            check_one_line(&title)?;
            let project = match project {
                Some(name) => Some(workit.load()?.project_named(&name).ok_or(format!("no project named {name}"))?),
                None => None,
            };
            let id = WorkId::new();
            let text = Text { title, created: ZonedDateTime::now().date(), body: String::new() };
            workit.request_with_text(&id, &text, |state| work::create(state, id.clone(), Work { project, ..Work::default() }))?;
            writeln!(out, "{id}")?;
        }
        Command::List { query } => {
            let (state, latest) = (workit.load()?, workit.latest()?);
            let project_of = |work: &Work| work.project.as_ref().map(|id| &state.projects[id].name);
            let mut matching: Vec<(&WorkId, &Work)> =
                state.works.iter().filter(|(_, work)| query.iter().all(|term| term.matches(work, &state))).collect();
            matching.sort_by_key(|(id, work)| (project_of(work), work.status, latest[*id].created));
            for (id, work) in matching {
                let project = project_of(work).map_or("-".to_owned(), ToString::to_string);
                writeln!(out, "{id}\t{project}\t{}\t{}", work.status, latest[id].title)?;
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
            write!(out, "{}", markdown::render(revision, state.work(&id)?, &text, &state))?;
        }
        Command::Show { id, at: Some(at) } => {
            let versions = workit.versions(&id)?;
            let old = versions.iter().find(|version| version.revision == at).ok_or(format!("{id} has no revision {at}"))?;
            write!(out, "{}", markdown::render(at, &old.work, &old.text, &workit.load()?))?;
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
        Command::Edit { id, status, project, title, blocked_by, derives_from, body, force } => {
            let state = workit.load()?;
            let mut work = state.work(&id)?.clone();
            let (_, mut text) = workit.text(&id)?;
            if let Some(status) = status {
                work.status = status;
            }
            if let Some(name) = project {
                work.project = match name.as_str() {
                    "" => None,
                    _ => Some(state.project_named(&name.parse()?).ok_or(format!("no project named {name}"))?),
                };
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
            if let Some(body) = body {
                text.body = match body.as_str() {
                    "-" => String::from_utf8(run.stdin.clone().ok_or("pipe the body into --body -")?)?,
                    _ => body,
                };
            }
            if work.status.is_finished() && !state.is_finished(&id) && !force {
                check_committed(workit, &state, &id)?;
            }
            let actor = caller.map_or(Actor::Outside, |sandbox| Actor::Inside(sandbox.clone()));
            workit.request_with_text(&id, &text, |state| work::apply(state, &actor, id.clone(), work))?;
        }
        Command::Launch { id } => {
            workit.launch(id)?;
        }
        Command::Release { id, force } => {
            if !force {
                check_committed(workit, &workit.load()?, &id)?;
            }
            workit.request(|state| workspace::release(state, id))?;
        }
        Command::Me => {
            let sandbox = caller.ok_or("not in a sandbox")?.clone();
            let state = workit.load()?;
            if state.desk.sandbox.as_ref() == Some(&sandbox) {
                let session = state.desk.session.as_ref().map_or("-".to_owned(), ToString::to_string);
                write!(out, "desk\nsandbox\t{sandbox}\nsession\t{session}\n\n{DESK_GUIDE}")?;
            } else {
                let work = state.sandboxes.get(&sandbox).ok_or(format!("sandbox {sandbox} is not open"))?;
                let session = (state.running.get(work) == Some(&sandbox)).then(|| &state.sessions[work]);
                writeln!(out, "work\t{work}\nsandbox\t{sandbox}")?;
                writeln!(out, "session\t{}", session.map_or("-".to_owned(), ToString::to_string))?;
            }
        }
        Command::Peek { agent } => {
            let frame = workit.peek(&agent_sandbox(&workit.load()?, &agent)?)?;
            let rows: Vec<String> = frame
                .cells
                .chunks(usize::from(frame.cols))
                .map(|row| row.iter().filter(|cell| !cell.spacer).map(|cell| if cell.text.is_empty() { " " } else { &cell.text }).collect::<String>().trim_end().to_owned())
                .collect();
            let shown = rows.iter().rposition(|row| !row.is_empty()).map_or(0, |last| last + 1);
            rows[..shown].iter().try_for_each(|row| writeln!(out, "{row}"))?;
        }
        Command::Poke { agent, message } => {
            let message = match message.as_str() {
                "-" => String::from_utf8(run.stdin.clone().ok_or("pipe the message into -")?)?,
                _ => message,
            };
            let state = workit.load()?;
            let sender = sender(&state, caller);
            workit.poke(&agent_sandbox(&state, &agent)?, &format!("# workit poke from {sender}\n\n{message}"))?;
            eprintln!("workit server: {sender} poked {agent}");
        }
        Command::Tutorial => write!(out, "{TUTORIAL}")?,
    }
    Ok(())
}

/// The sandbox an agent runs in: the Desk's for `desk`, else that of the Work
/// whose id it is.
fn agent_sandbox(state: &State, agent: &str) -> Result<SandboxId, Box<dyn Error>> {
    let sandbox = match agent {
        "desk" => state.desk.sandbox.clone(),
        work => state.running.get(&work.parse::<WorkId>()?).cloned(),
    };
    Ok(sandbox.ok_or(format!("no agent runs for {agent}"))?)
}

/// Who a command comes from, as a poke names it: the Work whose sandbox it
/// runs in, the Desk, or any process outside every sandbox.
fn sender(state: &State, caller: Option<&SandboxId>) -> String {
    match caller {
        None => "outside".into(),
        Some(sandbox) if state.desk.sandbox.as_ref() == Some(sandbox) => "desk".into(),
        Some(sandbox) => state.sandboxes.get(sandbox).map_or(sandbox.to_string(), ToString::to_string),
    }
}

/// Refuses to drop a workspace's uncommitted changes without --force.
fn check_committed(workit: &Workit, state: &State, id: &WorkId) -> Result<(), Box<dyn Error>> {
    if state.workspaces.contains(id) && workit.is_dirty(id)? {
        return Err(format!("{id} has uncommitted changes in its workspace; commit them, or pass --force to drop them").into());
    }
    Ok(())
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
