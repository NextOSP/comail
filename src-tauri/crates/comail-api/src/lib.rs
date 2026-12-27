//! What a host offers its interface: every command that only needs a [`Core`],
//! and the events a Core sends back. The desktop app, the phone app and the
//! server all go through here, so a command means the same in each.

mod commands;
pub mod connection;
pub mod events;
#[cfg(feature = "client")]
pub mod http;
pub mod inputs;
pub mod replica;
pub mod server;

pub use commands::{COMMANDS, dispatch};

/// Opens a web page (a sign-in or consent screen) for the user.
pub type OpenUrl = Box<dyn FnOnce(String) + Send>;

/// Where a command runs when the interface works from a local copy of a
/// mailbox that a server owns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// Answered from the local copy.
    LocalRead,
    /// Applied to the local copy at once, then repeated on the server.
    OfflineOp,
    /// Needs the server.
    Online,
    /// Concerns this device or its files. A server must never run it for a
    /// client: several of these take or return file paths.
    DeviceOnly,
}

/// The policy of a command, or `None` when it isn't one of [`COMMANDS`].
pub fn policy(command: &str) -> Option<Policy> {
    COMMANDS
        .iter()
        .find(|(name, _)| *name == command)
        .map(|(_, policy)| *policy)
}
