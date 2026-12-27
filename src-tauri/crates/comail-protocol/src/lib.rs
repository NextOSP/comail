//! What Slim Email's apps and a Slim Email server say to each other.
//!
//! One server belongs to one person. The server holds the mailbox; every app
//! keeps a *replica* (a local copy) and an *outbox* of changes it has not yet
//! handed over.
//!
//! All bodies are JSON with camelCase keys. A reader ignores keys it doesn't
//! know, so adding an optional field needs no new version. Anything that
//! changes the meaning of an existing field raises [`PROTOCOL`].
//!
//! | Request | Body | Reply |
//! |---|---|---|
//! | `GET /v1/info` (no login) | | [`info::ServerInfo`] |
//! | `POST /v1/prove` (no login) | [`prove::ProofRequest`] | [`prove::Proof`] |
//! | `POST /v1/setup` (no login) | [`connect::SetupRequest`] | [`connect::SetupReply`] |
//! | `POST /v1/login` (no login) | [`connect::LoginRequest`] | [`connect::DeviceLogin`] |
//! | `POST /v1/logout` | | 204 |
//! | `POST /v1/password` | [`connect::PasswordChange`] | 204; every other device is signed out |
//! | `GET /v1/recovery-key` | | [`connect::RecoveryKeyReply`], or 404 once confirmed |
//! | `POST /v1/recovery-key/confirm` | | 204 |
//! | `GET /v1/devices` | | a list of [`connect::Device`] |
//! | `DELETE /v1/devices/{id}` | | 204 |
//! | `POST /v1/pairing` | | [`connect::PairingReply`] |
//! | `POST /v1/pairing/claim` (no login) | [`connect::ClaimRequest`] | [`connect::DeviceLogin`] |
//! | `GET /v1/sync?epoch=&cursor=&limit=&bodies=` | | [`sync::SyncPage`] |
//! | `POST /v1/ops` | [`ops::OpsRequest`] | [`ops::OpsReply`] |
//! | `PUT /v1/blobs/{id}` | the bytes | 204 |
//! | `GET /v1/blobs/{id}` | | the bytes |
//! | `GET /v1/attachments/{id}` | | the bytes of a message's attachment (its `attachments` row id) |
//! | `POST /v1/rpc/{command}` | the command's arguments | the command's reply, or 202 with [`signin::SignInPending`] |
//! | `GET /v1/sign-ins/{id}` | | 202 while it waits, then the command's reply |
//! | `POST /v1/sign-ins/redirect` | [`signin::Redirect`] | 204 |
//! | `POST /v1/opens/check` | | [`opens::OpensCheck`] |
//! | `GET /v1/events` | | a WebSocket of [`sync::Event`] |
//! | `POST /v1/move` | [`moving::MoveBegin`] | [`moving::MoveStatus`] |
//! | `PUT /v1/move/{id}/bundle` | [`moving::MoveBundle`] | [`moving::MoveStatus`] |
//! | `PUT /v1/move/{id}/secrets` | [`moving::MoveSecrets`] | [`moving::MoveStatus`] |
//! | `GET /v1/move/{id}` | | [`moving::MoveStatus`] |
//! | `POST /v1/move/{id}/commit` | [`moving::MoveCommit`] | [`moving::MoveStatus`] |
//! | `POST /v1/move/{id}/cancel` | | [`moving::MoveStatus`] |
//! | `POST /v1/move/{id}/abandon` | | [`moving::MoveStatus`] |
//!
//! Every request except those marked carries `Authorization: Bearer <device
//! token>`, and every request carries [`PROTOCOL_HEADER`]. A refused request
//! has a 4xx or 5xx status and an [`error::ApiError`] body.
//!
//! When a command itself fails, `rpc` and `sign-ins` answer 422 with the error
//! the interface translates (`code`, `message` and perhaps `messageKey`), not an
//! [`error::ApiError`].
//!
//! `rpc` refuses commands that belong to the device or take a file path with
//! `invalid`, and commands it doesn't know with `not_found`.

pub mod blob;
pub mod connect;
pub mod error;
pub mod info;
pub mod moving;
pub mod opens;
pub mod ops;
pub mod prove;
pub mod secret;
pub mod signin;
pub mod sync;

/// The version this crate describes.
pub const PROTOCOL: u32 = 1;

/// Header naming the version a client speaks. The server answers
/// [`error::ErrorCode::ProtocolUnsupported`] when it doesn't speak it.
pub const PROTOCOL_HEADER: &str = "slim-protocol";

/// Header with the [`info::ServerInfo::server_id`] the client expects. It is on
/// every request once the client knows the id. A server with another id answers
/// [`error::ErrorCode::OtherServer`] before it looks at anything else, the
/// token included.
pub const SERVER_HEADER: &str = "slim-server";
