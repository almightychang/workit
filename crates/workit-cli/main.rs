use std::env;
use std::error::Error;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::ExitCode;

mod markdown;
mod query;

use clap::Parser;
use jiff::ZonedDateTime;
use query::Term;
use workit_server::domain::{Actor, Project, Status, Ticket, WorkId};
use workit_server::store::Store;

const BIN: &str = env!("CARGO_BIN_NAME");
const TUTORIAL: &str = include_str!("tutorial.md");
const DATABASE: &str = "WORKIT_DB";
const ACTIVE_LIMIT: usize = 4;

#[derive(Parser)]
#[command(name = BIN, after_help = rules())]
enum Command {
    /// Create a Work and print its id
    New {
        title: String,
        #[arg(long)]
        project: Option<Project>,
    },
    /// Print matching Works, one per line: id, project, status, title
    List {
        /// Every term must match; a term matches any of its comma-separated values.
        /// e.g. `status:to-do,in-progress project:flashinfer`, `project:_` for none
        query: Vec<Term>,
    },
    /// Print a Work's ticket as text
    Show { id: WorkId },
    /// Replace a Work's ticket with the text read from stdin
    Apply { id: WorkId },
    /// Print the full guide for humans and agents
    Tutorial,
}

fn rules() -> String {
    format!(
        "Change a Work with `{BIN} show <id> | ... | {BIN} apply <id>`.\n\
         status is one of: {}\n\
         The database is the file named by ${DATABASE}.\n\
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

fn open() -> Result<Store, Box<dyn Error>> {
    let path = env::var_os(DATABASE).map(PathBuf::from).ok_or(format!("set {DATABASE} to the database file"))?;
    Ok(Store::open(&path)?)
}

fn run(command: Command) -> Result<(), Box<dyn Error>> {
    match command {
        Command::New { title, project } => {
            if title.contains('\n') {
                return Err("a title is one line".into());
            }
            let id = WorkId::new();
            let ticket = Ticket::new(project, title, ZonedDateTime::now().date());
            open()?.request(ACTIVE_LIMIT, |server| server.create_work(id, ticket))?;
            println!("{id}");
        }
        Command::List { query } => {
            let server = open()?.load(ACTIVE_LIMIT)?;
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
            let server = open()?.load(ACTIVE_LIMIT)?;
            print!("{}", markdown::render(server.db().works.ticket(id)?));
        }
        Command::Apply { id } => {
            let mut text = String::new();
            io::stdin().read_to_string(&mut text)?;
            let ticket = markdown::parse(&text)?;
            open()?.request(ACTIVE_LIMIT, |server| server.apply(&Actor::Outside, id, ticket))?;
        }
        Command::Tutorial => print!("{TUTORIAL}"),
    }
    Ok(())
}
