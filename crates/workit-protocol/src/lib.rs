//! What clients and the server say over `$WORKIT_HOME/workit.sock`. Each
//! message is its length, four bytes little-endian, then its postcard body.
//! A connection opens with a `Hello` and runs one command.

use std::io::{self, Read, Write};
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SOCKET: &str = "workit.sock";

#[derive(Debug, Serialize, Deserialize)]
pub struct Hello {
    pub version: String,
    pub run: Run,
}

/// A command line, run as if from `dir`.
#[derive(Debug, Serialize, Deserialize)]
pub struct Run {
    pub args: Vec<String>,
    pub dir: PathBuf,
    /// What was piped in, if anything was.
    pub stdin: Option<Vec<u8>>,
    /// The sandbox the command comes from, as its `WORKIT_SANDBOX` says.
    pub sandbox: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Ran {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub code: u8,
}

pub fn encode(message: &impl Serialize) -> Vec<u8> {
    let body = postcard::to_stdvec(message).expect("messages are plain data");
    let length = u32::try_from(body.len()).expect("a message fits in 4 GiB");
    [length.to_le_bytes().as_slice(), &body].concat()
}

pub fn decode<T: DeserializeOwned>(body: &[u8]) -> io::Result<T> {
    postcard::from_bytes(body).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

pub fn send(to: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    to.write_all(&encode(message))
}

pub fn receive<T: DeserializeOwned>(from: &mut impl Read) -> io::Result<T> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let mut body = vec![0; u32::from_le_bytes(length) as usize];
    from.read_exact(&mut body)?;
    decode(&body)
}
