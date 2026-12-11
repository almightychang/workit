use std::env;
use std::error::Error;
use std::process::ExitCode;

use clap::Parser;
use domain::{Status, Task, TaskId};
use jiff::ZonedDateTime;
use store::Store;

const BIN: &str = env!("CARGO_BIN_NAME");
const TUTORIAL: &str = include_str!("tutorial.md");

#[derive(Parser)]
#[command(name = BIN, after_help = rules())]
enum Command {
    /// Create a task and print the path of its task.md
    New { title: String },
    /// Print one task per line: id, status, title
    List,
    /// Print the full guide for humans and agents
    Tutorial,
}

fn statuses() -> String {
    Status::ALL.map(|status| status.to_string()).join(", ")
}

fn rules() -> String {
    format!(
        "Tasks live in .backlog/<id>/task.md. Edit them directly.\n\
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
        Command::New { title } => {
            let task = Task::new(TaskId::new(), title, ZonedDateTime::now().date());
            println!("{}", store.create(&task)?.display());
        }
        Command::List => {
            let mut tasks = store.list()?;
            tasks.sort_by_key(|task| (task.status, task.created));
            for task in tasks {
                println!("{}\t{}\t{}", task.id, task.status, task.title);
            }
        }
        Command::Tutorial => print!("{TUTORIAL}"),
    }
    Ok(())
}
