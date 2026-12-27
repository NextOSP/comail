//! Refused requests.

use serde::{Deserialize, Serialize};

/// The body of every 4xx and 5xx reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    pub code: ErrorCode,
    /// English text for a log. Apps show their own words for `code`. It never
    /// quotes mail, addresses or secrets.
    pub message: String,
    /// Wait at least this long before trying again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        ApiError {
            code,
            message: message.into(),
            retry_after_ms: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// HTTP 401. The device token is unknown or was revoked. The app stops syncing
    /// and asks for a new login. It keeps its replica and its outbox.
    Unauthorized,
    /// 401, from `/v1/login`: the name or the password is wrong.
    WrongLogin,
    /// HTTP 421. This isn't the server the client is connected to: see
    /// [`crate::SERVER_HEADER`]. The app stops syncing and keeps its replica
    /// and its outbox.
    OtherServer,
    /// HTTP 403. The setup or pairing code is wrong, used or expired.
    WrongCode,
    /// HTTP 400. The request doesn't make sense. Sending it again won't help.
    Invalid,
    /// HTTP 409. The server already has its owner.
    AlreadySetUp,
    /// HTTP 400. Not a name or a password the server accepts for its owner.
    BadLogin,
    BadPassword,
    /// HTTP 409. Revoke a device first.
    DeviceLimit,
    /// HTTP 429. Too many wrong logins or codes; see `retryAfterMs`.
    TooManyAttempts,
    /// 404.
    NotFound,
    /// HTTP 409. The cursor can't be continued: see [`crate::sync::SyncPage::epoch`].
    Reset,
    /// HTTP 409. The move is in a state that doesn't allow this request. Ask for
    /// its [`crate::moving::MoveStatus`].
    WrongState,
    /// HTTP 409. An op id was used before with different contents.
    OpReused,
    /// 413.
    TooLarge,
    /// HTTP 422. The bytes don't match the blob id.
    BlobMismatch,
    /// HTTP 426. The server doesn't speak the client's protocol version.
    ProtocolUnsupported,
    /// HTTP 503. Try again later.
    Busy,
    /// HTTP 507. The server's disk is nearly full. Nothing was stored.
    StorageFull,
    /// 500.
    Internal,
    /// A code from a newer version. Treat it by the HTTP status alone.
    #[serde(other)]
    Unknown,
}

impl ErrorCode {
    /// The HTTP status a server sends with this code.
    pub fn status(self) -> u16 {
        match self {
            ErrorCode::Unauthorized | ErrorCode::WrongLogin => 401,
            ErrorCode::OtherServer => 421,
            ErrorCode::WrongCode => 403,
            ErrorCode::Invalid | ErrorCode::BadLogin | ErrorCode::BadPassword => 400,
            ErrorCode::TooManyAttempts => 429,
            ErrorCode::NotFound => 404,
            ErrorCode::Reset
            | ErrorCode::WrongState
            | ErrorCode::OpReused
            | ErrorCode::AlreadySetUp
            | ErrorCode::DeviceLimit => 409,
            ErrorCode::TooLarge => 413,
            ErrorCode::BlobMismatch => 422,
            ErrorCode::ProtocolUnsupported => 426,
            ErrorCode::Busy => 503,
            ErrorCode::StorageFull => 507,
            ErrorCode::Internal | ErrorCode::Unknown => 500,
        }
    }

    /// Whether the same request may succeed later without anyone acting.
    pub fn is_temporary(self) -> bool {
        matches!(
            self,
            ErrorCode::Busy | ErrorCode::Internal | ErrorCode::StorageFull | ErrorCode::Unknown
        )
    }
}
