//! The TUI's functional core: what the screen shows and what a person's
//! input asks for. It reads no terminal and talks to no server; the CLI's
//! event loop does that, and carries out the `Effect`s `App` returns.

pub mod app;
mod input;
pub mod item;
mod tree;
pub mod view;

pub use app::{App, Details, Effect, Input, Preview};
pub use input::input;
