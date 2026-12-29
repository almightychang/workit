use std::env;
use std::error::Error;
use std::path::PathBuf;
use std::process::ExitCode;

mod client;
mod command;
mod markdown;
mod query;
mod tui;

use workit_server::claude::Claude;
use workit_server::sandbox::Programs;

const SERVER: &str = "server";

const BIN: &str = env!("CARGO_BIN_NAME");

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
            Ok(command::run(&home, args)?)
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

/// Runs the server, which answers every client.
fn serve(home: PathBuf) -> Result<(), Box<dyn Error>> {
    let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let claude = env::home_dir().map(|home| Claude { home });
    let programs = Programs { shell: vec![shell], agent: vec!["claude".into(), "--permission-mode".into(), "auto".into()], claude };
    Ok(workit_server::serve(home, programs)?)
}
