use std::env;
use std::error::Error;
use std::process::ExitCode;

mod query;

use clap::Parser;
use domain::{Project, Status, Ticket, WorkId, Works};
use query::Term;
use jiff::ZonedDateTime;
use store::{Backlog, Store};

const BIN: &str = env!("CARGO_BIN_NAME");
const TUTORIAL: &str = include_str!("tutorial.md");

#[derive(Parser)]
#[command(name = BIN, after_help = rules())]
enum Command {
    /// Create a Work and print the path of its work.md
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
    /// Print the full guide for humans and agents
    Tutorial,
}

fn statuses() -> String {
    Status::ALL.map(|status| status.to_string()).join(", ")
}

fn rules() -> String {
    format!(
        "Works live in .backlog/<id>/work.md. Edit them directly.\n\
         status is one of: {}\n\
         Run `{BIN} tutorial` for the full guide.",
        statuses(),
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

fn run(command: Command) -> Result<(), Box<dyn Error>> {
    let store = Store::locate(&env::current_dir()?);
    match command {
        Command::New { title, project } => {
            let ticket = Ticket::new(project, title, ZonedDateTime::now().date());
            println!("{}", store.create(WorkId::new(), &ticket)?.display());
        }
        Command::List { query } => {
            let Backlog { tickets, broken } = store.load()?;
            let works = Works::new(tickets);
            let mut matching: Vec<(&WorkId, &Ticket)> = works
                .tickets()
                .iter()
                .filter(|(_, ticket)| query.iter().all(|term| term.matches(ticket)))
                .collect();
            matching.sort_by_key(|(_, t)| (&t.project, t.status, t.created));
            for (id, ticket) in matching {
                let project = ticket.project.as_ref().map_or("-".to_owned(), |p| p.to_string());
                println!("{id}\t{project}\t{}\t{}", ticket.status, ticket.title);
            }
            for file in &broken {
                eprintln!("{BIN}: {}: {}", store.work_file(file.id).display(), file.reason);
            }
            let problems = works.problems();
            for problem in &problems {
                eprintln!("{BIN}: {problem}");
            }
            let count = broken.len() + problems.len();
            if count > 0 {
                return Err(format!("{count} problem(s) found").into());
            }
        }
        Command::Tutorial => print!("{TUTORIAL}"),
    }
    Ok(())
}
