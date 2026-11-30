use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("network error: {0}")]
    Network(String),
    #[error("imap error: {0}")]
    Imap(String),
    #[error("smtp error: {0}")]
    Smtp(String),
    #[error("tls error: {0}")]
    Tls(String),
    #[error("auth failed: {0}")]
    Auth(String),
    #[error("account needs re-authentication")]
    NeedsReauth,
    #[error("keyring error: {0}")]
    Keyring(String),
    #[error("mime error: {0}")]
    Mime(String),
    #[error("caldav error: {0}")]
    CalDav(String),
    #[error(
        "This event changed since you opened it. Reopen it to review the latest version before saving."
    )]
    CalendarEventChanged,
    #[error("carddav error: {0}")]
    CardDav(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("permanent deletion rejected: {0}")]
    DeleteRejected(String),
    #[error("action deferred: {0}")]
    ActionDeferred(String),
    #[error("action rejected: {0}")]
    ActionRejected(String),
    #[error("offline")]
    Offline,
    #[error("AI is not configured")]
    AiNotConfigured,
    #[error("{0}")]
    Other(String),
    #[error("{source}")]
    Localized {
        key: &'static str,
        source: Box<CoreError>,
    },
}

impl CoreError {
    /// Stable, language-agnostic token identifying the error variant. The
    /// frontend maps this to a localized message (see src/i18n/locales/*/errors.json);
    /// the human-readable Display string is only a fallback.
    pub fn code(&self) -> &'static str {
        match self {
            CoreError::Db(_) => "db",
            CoreError::Io(_) => "io",
            CoreError::Network(_) => "network",
            CoreError::Imap(_) => "imap",
            CoreError::Smtp(_) => "smtp",
            CoreError::Tls(_) => "tls",
            CoreError::Auth(_) => "auth",
            CoreError::NeedsReauth => "needs_reauth",
            CoreError::Keyring(_) => "keyring",
            CoreError::Mime(_) => "mime",
            CoreError::CalDav(_) => "caldav",
            CoreError::CalendarEventChanged => "calendar_event_changed",
            CoreError::CardDav(_) => "carddav",
            CoreError::NotFound(_) => "not_found",
            CoreError::Offline => "offline",
            CoreError::DeleteRejected(_) => "delete_rejected",
            CoreError::ActionDeferred(_) => "action_deferred",
            CoreError::ActionRejected(_) => "action_rejected",
            CoreError::AiNotConfigured => "ai_not_configured",
            CoreError::Other(_) => "other",
            CoreError::Localized { source, .. } => source.code(),
        }
    }

    pub(crate) fn localized(self, key: &'static str) -> Self {
        Self::Localized {
            key,
            source: Box::new(self),
        }
    }

    pub fn message_key(&self) -> Option<&'static str> {
        match self {
            Self::Localized { key, .. } => Some(key),
            _ => None,
        }
    }

    pub(crate) fn underlying(&self) -> &Self {
        match self {
            Self::Localized { source, .. } => source.underlying(),
            error => error,
        }
    }

    pub(crate) fn localize_unique(error: rusqlite::Error, key: &'static str) -> Self {
        if error
            .sqlite_error()
            .is_some_and(|e| e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
        {
            Self::Db(error).localized(key)
        } else {
            Self::Db(error)
        }
    }

    /// More specific instructions can be translated while the public error
    /// category and original diagnostic remain available to existing callers.
    pub fn to_ipc_json(&self) -> String {
        let mut error = serde_json::json!({ "code": self.code(), "message": self.to_string() });
        if let Some(key) = self.message_key() {
            error["messageKey"] = key.into();
        }
        error.to_string()
    }
}

impl From<anyhow::Error> for CoreError {
    fn from(e: anyhow::Error) -> Self {
        CoreError::Other(e.to_string())
    }
}

impl From<keyring::Error> for CoreError {
    fn from(e: keyring::Error) -> Self {
        CoreError::Keyring(e.to_string())
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(e: serde_json::Error) -> Self {
        CoreError::Other(format!("json: {e}"))
    }
}

pub type Result<T> = std::result::Result<T, CoreError>;
