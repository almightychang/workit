//! The TUI's functional core: what the screen shows and what a person's
//! input asks for. It reads no terminal and talks to no server; the CLI's
//! event loop does that: it carries out the `Effect`s `App` returns, keeps
//! up the `Subscription`s it asks for, and hands it each answer of the server.

pub mod app;
mod cursor;
mod input;
pub mod item;
mod landing;
mod list;
mod search;
mod tree;
pub mod view;

pub use app::{App, Details, Effect, Input, Problem, Subscription};
pub use input::input;
