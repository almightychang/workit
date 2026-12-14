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
use workit_server::domain::{Actor, Project, Status, Ticket, WorkId};

const BIN: &str = env!("CARGO_BIN_NAME");
const TUTORIAL: &str = include_str!("tutorial.md");
const HOME: &str = "WORKIT_HOME";
const ACTIVE_LIMIT: usize = 4;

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
        project: Option<Project>,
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
    /// Clone a repository as project `owner/repo`
    Add { name: Project, url: String },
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
    let workit = Workit::start(home, ACTIVE_LIMIT, programs)?;
    for (folder, error) in workit.collect_garbage()? {
        eprintln!("{BIN}: could not remove {folder}: {error}");
    }
    Ok(workit)
}

fn run(command: Command) -> Result<(), Box<dyn Error>> {
    match command {
        Command::Project(ProjectCommand::Add { name, url }) => {
            open()?.request(|server| server.add_project(name, url.as_str().into()))?;
        }
        Command::New { title, project } => {
            if title.contains('\n') {
                return Err("a title is one line".into());
            }
            let id = WorkId::new();
            let ticket = Ticket::new(project, title, ZonedDateTime::now().date());
            open()?.request(|server| server.create_work(id, ticket))?;
            println!("{id}");
        }
        Command::List { query } => {
            let server = open()?.load()?;
            let mut matching: Vec<(&WorkId, &Ticket)> = server
                .db()
                .works
                .tickets()
                .iter()
                .filter(|(_, ticket)| query.iter().all(|term| term.matches(ticket)))
                .collect();
            matching.sort_by_key(|(_, t)| (&t.project, t.status, t.created));
            for (id, ticket) in matching {
                let project = ticket.project.as_ref().map_or("-".to_owned(), |p| p.to_string());
                println!("{id}\t{project}\t{}\t{}", ticket.status, ticket.title);
            }
        }
        Command::Show { id } => {
            let server = open()?.load()?;
            print!("{}", markdown::render(server.db().works.ticket(id)?));
        }
        Command::Apply { id } => {
            let mut text = String::new();
            io::stdin().read_to_string(&mut text)?;
            let ticket = markdown::parse(&text)?;
            open()?.request(|server| server.apply(&Actor::Outside, id, ticket))?;
        }
        Command::Tutorial => print!("{TUTORIAL}"),
    }
    Ok(())
}
