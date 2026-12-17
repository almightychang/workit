//! How long a person interacting with a sandbox waits for its screen and
//! for their keys, while the server is busy otherwise. Run it on purpose:
//! `cargo test -p workit-cli --test latency -- --ignored --nocapture`.

use std::fs::File;
use std::hash::{DefaultHasher, Hasher};
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use workit_protocol::{Ask, Command as Line, Input, Key, KeyCode, Reply, Request};

const SAMPLE: Duration = Duration::from_secs(8);
const FRAME_EVERY: Duration = Duration::from_millis(33);

/// The build of the `workit` binary, as the server checks it.
fn build() -> u64 {
    let mut executable = File::open(env!("CARGO_BIN_EXE_workit")).unwrap();
    let (mut hasher, mut chunk) = (DefaultHasher::new(), vec![0; 1 << 20]);
    loop {
        match executable.read(&mut chunk).unwrap() {
            0 => return hasher.finish(),
            read => hasher.write(&chunk[..read]),
        }
    }
}

struct Client {
    stream: UnixStream,
    build: u64,
}

impl Client {
    fn connect(home: &Path, build: u64) -> Client {
        Client { stream: UnixStream::connect(workit_protocol::socket(home)).unwrap(), build }
    }

    fn ask(&mut self, ask: Ask) -> Reply {
        workit_protocol::send(&mut self.stream, &Request { build: self.build, ask }).unwrap();
        workit_protocol::receive(&mut self.stream).unwrap()
    }

    fn run(&mut self, args: &[&str]) -> String {
        let command = Line { args: args.iter().map(ToString::to_string).collect(), dir: "/".into(), stdin: None };
        match self.ask(Ask::Run(command)) {
            Reply::Output(output) => String::from_utf8_lossy(&output.stdout).trim().to_owned(),
            other => panic!("{other:?}"),
        }
    }
}

fn workit(data: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_workit")).args(args).env("XDG_DATA_HOME", data).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A repository with one commit, for the project.
fn repository(at: &Path) {
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(at).output().unwrap().status.success());
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(at.join("README"), "probe\n").unwrap();
    git(&["add", "README"]);
    git(&["-c", "user.name=probe", "-c", "user.email=probe@example.com", "commit", "-q", "-m", "probe"]);
}

#[derive(Clone, Copy, PartialEq)]
enum Load {
    Agents,
    Launches,
    Cpu,
}

/// Starts each load, returning what stops it.
fn load(home: &Path, build: u64, loads: &[Load]) -> (Arc<AtomicBool>, Vec<thread::JoinHandle<()>>, Vec<Child>) {
    let stop = Arc::new(AtomicBool::new(false));
    let mut threads = Vec::new();
    let mut burners = Vec::new();
    for load in loads {
        match load {
            Load::Agents => {
                for _ in 0..4 {
                    let (stop, home) = (stop.clone(), home.to_owned());
                    threads.push(thread::spawn(move || {
                        let mut client = Client::connect(&home, build);
                        let id = client.run(&["list"]).split('\t').next().unwrap_or_default().to_owned();
                        while !stop.load(Ordering::Relaxed) {
                            client.run(&["show", &id]);
                            client.ask(Ask::Overview);
                        }
                    }));
                }
            }
            Load::Launches => {
                let (stop, home) = (stop.clone(), home.to_owned());
                threads.push(thread::spawn(move || {
                    let mut client = Client::connect(&home, build);
                    while !stop.load(Ordering::Relaxed) {
                        let id = client.run(&["new", "launched", "--project", "p"]);
                        client.ask(Ask::OpenShell { work: id.clone() });
                        client.run(&["release", &id]);
                    }
                }));
            }
            Load::Cpu => {
                for _ in 0..thread::available_parallelism().unwrap().get() {
                    burners.push(Command::new("sh").args(["-c", "while :; do :; done"]).stdout(Stdio::null()).spawn().unwrap());
                }
            }
        }
    }
    (stop, threads, burners)
}

fn percentiles(name: &str, mut waits: Vec<Duration>) {
    waits.sort();
    let at = |p: f64| waits[((waits.len() - 1) as f64 * p) as usize].as_secs_f64() * 1000.0;
    println!("  {name:<7} n={:<4} p50 {:>7.1}ms  p95 {:>7.1}ms  p99 {:>7.1}ms  max {:>7.1}ms", waits.len(), at(0.5), at(0.95), at(0.99), at(1.0));
}

#[test]
#[ignore]
fn how_long_interacting_waits_under_load() {
    let data = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    repository(repo.path());
    workit(data.path(), &["project", "add", "p", &repo.path().display().to_string()]);
    let work = workit(data.path(), &["new", "probe", "--project", "p"]);
    let home = data.path().join("workit");
    let build = build();
    let mut client = Client::connect(&home, build);
    let Reply::Opened { sandbox } = client.ask(Ask::OpenShell { work }) else { panic!("no shell") };

    let scenarios: [(&str, &[Load]); 5] = [
        ("idle", &[]),
        ("agents", &[Load::Agents]),
        ("launches", &[Load::Launches]),
        ("cpu", &[Load::Cpu]),
        ("all", &[Load::Agents, Load::Launches, Load::Cpu]),
    ];
    for (name, loads) in scenarios {
        let (stop, threads, mut burners) = load(&home, build, loads);
        thread::sleep(Duration::from_millis(500));
        let (mut screens, mut keys) = (Vec::new(), Vec::new());
        let started = Instant::now();
        while started.elapsed() < SAMPLE {
            let asked = Instant::now();
            client.ask(Ask::Screen { sandbox: sandbox.clone(), cols: 120, rows: 40, since: None });
            screens.push(asked.elapsed());
            let asked = Instant::now();
            client.ask(Ask::Send { sandbox: sandbox.clone(), input: Input::Key(Key::new(KeyCode::Char(' '))) });
            keys.push(asked.elapsed());
            thread::sleep(FRAME_EVERY.saturating_sub(asked.elapsed()));
        }
        stop.store(true, Ordering::Relaxed);
        burners.iter_mut().for_each(|burner| burner.kill().unwrap_or(()));
        threads.into_iter().for_each(|thread| thread.join().unwrap());
        println!("{name}");
        percentiles("screen", screens);
        percentiles("key", keys);
    }
    workit(data.path(), &["server", "stop"]);
}
