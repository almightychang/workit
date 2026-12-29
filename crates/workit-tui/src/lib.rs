//! The TUI's functional core: what the screen shows and what a person's
//! input asks for. It reads no terminal and talks to no server; the CLI's
//! event loop does that: it carries out the `Effect`s `App` returns, keeps
//! up the `Subscription`s it asks for, and hands it each server `Response`.

pub mod app;
mod input;
pub mod item;
mod landing;
mod search;
mod tree;
pub mod view;

pub use app::{App, Details, Effect, Input, Problem, Response, Subscription};
pub use input::input;
