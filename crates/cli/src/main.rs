use std::env;
use std::error::Error;
use std::process::ExitCode;

mod query;

use clap::Parser;
use domain::{Project, Status, Task, TaskId};
use query::Term;
use jiff::ZonedDateTime;
use store::{Listing, Store};

const BIN: &str = env!("CARGO_BIN_NAME");
const TUTORIAL: &str = include_str!("tutorial.md");

#[derive(Parser)]
#[command(name = BIN, after_help = rules())]
enum Command {
    /// Create a task and print the path of its task.md
    New {
        title: String,
        #[arg(long)]
        project: Option<Project>,
    },
    /// Print matching tasks, one per line: id, project, status, title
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
        "Tasks live in .backlog/<project>/<id>/task.md, or .backlog/_/<id>/task.md\n\
         without a project. Edit them directly.\n\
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
            let task = Task::new(TaskId::new(), project, title, ZonedDateTime::now().date());
            println!("{}", store.create(&task)?.display());
        }
        Command::List { query } => {
            let Listing { mut tasks, broken } = store.list()?;
            tasks.retain(|task| query.iter().all(|term| term.matches(task)));
            tasks.sort_by(|a, b| {
                (&a.project, a.status, a.created).cmp(&(&b.project, b.status, b.created))
            });
            for task in tasks {
                let project = task.project.map_or("-".to_owned(), |p| p.to_string());
                println!("{}\t{project}\t{}\t{}", task.id, task.status, task.title);
            }
            for error in &broken {
                eprintln!("{BIN}: {error}");
            }
            if !broken.is_empty() {
                return Err(format!("{} task file(s) could not be read", broken.len()).into());
            }
        }
        Command::Tutorial => print!("{TUTORIAL}"),
    }
    Ok(())
}
