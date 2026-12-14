use std::env;
use std::error::Error;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::ExitCode;

mod markdown;
mod query;

use clap::{Parser, Subcommand};
use jiff::ZonedDateTime;
use query::Term;
use workit_server::Workit;
use workit_server::sandbox::Programs;
use workit_server::store::Text;
use workit_core::{Actor, Project, ProjectId, ProjectName, Status, Work, WorkId, project, work};

const BIN: &str = env!("CARGO_BIN_NAME");
const TUTORIAL: &str = include_str!("tutorial.md");
const HOME: &str = "WORKIT_HOME";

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
        /// e.g. `status:to-do,in-progress project:flashinfer-ai/flashinfer`, `project:_` for none
        query: Vec<Term>,
    },
    /// Print a Work's ticket as text
    Show { id: WorkId },
    /// Replace a Work's ticket with the text read from stdin
    Apply { id: WorkId },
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
        "Change a Work with `{BIN} show <id> | ... | {BIN} apply <id>`.\n\
         status is one of: {}\n\
         workit keeps its database, clones and workspaces in ${HOME}.\n\
         Run `{BIN} tutorial` for the full guide.",
        Status::ALL.map(|status| status.to_string()).join(", "),
    )
}

fn main() -> ExitCode {
    match run(Command::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{BIN}: {error}");
            ExitCode::FAILURE
        }
    }
}

fn open() -> Result<Workit, Box<dyn Error>> {
    let home = env::var_os(HOME).map(PathBuf::from).ok_or(format!("set {HOME} to workit's folder"))?;
    let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let programs = Programs { shell: vec![shell], agent: vec!["claude".into(), "--dangerously-skip-permissions".into()] };
    let workit = Workit::start(home, programs)?;
    for (folder, error) in workit.collect_garbage()? {
        eprintln!("{BIN}: could not remove {folder}: {error}");
    }
    Ok(workit)
}

fn run(command: Command) -> Result<(), Box<dyn Error>> {
    match command {
        Command::Project(ProjectCommand::Add { name, url }) => {
            let project = Project { name, url: url.as_str().into() };
            open()?.request(|state| project::add(state, ProjectId::new(), project))?;
        }
        Command::New { title, project } => {
            if title.contains('\n') {
                return Err("a title is one line".into());
            }
            let mut workit = open()?;
            let project = match project {
                Some(name) => Some(workit.load()?.project_named(&name).ok_or(format!("no project named {name}"))?),
                None => None,
            };
            let id = WorkId::new();
            let text = Text { title, created: ZonedDateTime::now().date(), body: String::new() };
            workit.request_with_text(&id, &text, |state| work::create(state, id.clone(), Work { project, ..Work::default() }))?;
            println!("{id}");
        }
        Command::List { query } => {
            let workit = open()?;
            let (state, titles) = (workit.load()?, workit.titles()?);
            let project_of = |work: &Work| work.project.as_ref().map(|id| &state.projects[id].name);
            let mut matching: Vec<(&WorkId, &Work)> =
                state.works.iter().filter(|(_, work)| query.iter().all(|term| term.matches(work, &state))).collect();
            matching.sort_by_key(|(id, work)| (project_of(work), work.status, titles[*id].1));
            for (id, work) in matching {
                let project = project_of(work).map_or("-".to_owned(), ToString::to_string);
                println!("{id}\t{project}\t{}\t{}", work.status, titles[id].0);
            }
        }
        Command::Show { id } => {
            let workit = open()?;
            let state = workit.load()?;
            print!("{}", markdown::render(state.work(&id)?, &workit.text(&id)?, &state));
        }
        Command::Apply { id } => {
            let mut text = String::new();
            io::stdin().read_to_string(&mut text)?;
            let mut workit = open()?;
            let (work, text) = markdown::parse(&text, &workit.load()?)?;
            workit.request_with_text(&id, &text, |state| work::apply(state, &Actor::Outside, id.clone(), work))?;
        }
        Command::Tutorial => print!("{TUTORIAL}"),
    }
    Ok(())
}
