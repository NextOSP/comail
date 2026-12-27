//! What a host offers its interface: every command that only needs a [`Core`],
//! and the events a Core sends back. The desktop app, the phone app and the
//! server all go through here, so a command means the same in each.

mod commands;
pub mod connection;
pub mod events;
#[cfg(feature = "client")]
pub mod http;
pub mod inputs;
pub mod moving;
pub mod replica;
pub mod server;
#[cfg(feature = "client")]
pub mod session;

pub use commands::{COMMANDS, dispatch};

pub use comail_core::OpenUrl;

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

/// The commands an app's [`session`] answers: about its own connection to a
/// server.
pub const SERVER_COMMANDS: &[&str] = &[
    "server_check",
    "server_connect",
    "server_connect_link",
    "server_devices",
    "server_disconnect",
    "server_host_start",
    "server_host_status",
    "server_host_stop",
    "server_move_cancel",
    "server_move_give_up",
    "server_move_preview",
    "server_move_progress",
    "server_move_start",
    "server_opens_check",
    "server_pairing_code",
    "server_recovery_key",
    "server_recovery_key_confirm",
    "server_recovery_key_save",
    "server_revoke_device",
    "server_set_up",
    "server_status",
];

/// The policy of a command, or `None` when it is neither one of [`COMMANDS`]
/// nor of [`SERVER_COMMANDS`].
pub fn policy(command: &str) -> Option<Policy> {
    if SERVER_COMMANDS.contains(&command) {
        return Some(Policy::DeviceOnly);
    }
    COMMANDS
        .iter()
        .find(|(name, _)| *name == command)
        .map(|(_, policy)| *policy)
}
