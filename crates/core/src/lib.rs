//! Core logic for Switchboard: profiles for separate Claude accounts, and the
//! commands that open Claude Desktop, terminals and dev containers for them.
//!
//! Nothing here depends on the GUI. Command builders take the target [`Os`]
//! as a parameter and return a [`CommandSpec`], so the macOS and Windows
//! behaviour is covered by unit tests that run on any machine.

pub mod cli;
pub mod command;
pub mod desktop;
pub mod devcontainer;
pub mod env;
pub mod error;
pub mod model;
pub mod quote;
pub mod shim;
pub mod store;
pub mod template;
pub mod terminal;

pub use command::CommandSpec;
pub use error::{Error, Result};
pub use model::{Config, Os, Profile, Project, TerminalApp, TerminalChoice};
