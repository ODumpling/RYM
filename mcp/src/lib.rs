//! Shares meeting material that the user approved with an MCP client on the same computer.
//!
//! The app holds a [`Broker`] while sharing is on. The client starts the `rym-mcp` program, which
//! is [`run`] and asks the broker through a Unix socket. docs/sharing.md has the design.
//!
//! Shared text and titles never go to a log or an error. The types that hold them have no `Debug`.

#![deny(clippy::print_stdout, clippy::print_stderr, clippy::dbg_macro)]

mod broker;
mod output;
mod protocol;
mod server;
mod socket;

pub use broker::{Active, Broker, Material, Passage, clock};
pub use protocol::Kind;
pub use server::run;
