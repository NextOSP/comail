//! Signing in to a mail provider in the browser.
//!
//! Google and Microsoft don't send people back to a home server's address, so
//! the app catches the redirect (on a local port or by its own link scheme) and
//! passes it on. The server made the sign-in's secret (PKCE) and never sends it,
//! so what the app passes on is useless to anyone else.

use crate::secret::Secret;
use serde::{Deserialize, Serialize};

/// Header of a `rpc` request that may open a sign-in page: the address where
/// the app catches the redirect.
pub const REDIRECT_HEADER: &str = "slim-redirect-uri";

/// The 202 reply of a command that needs the browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInPending {
    pub sign_in: SignInStarted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInStarted {
    /// For `GET /v1/sign-ins/{id}`.
    pub id: String,
    /// The page to open.
    pub url: String,
}

/// What the provider added to the redirect: `code`, or `error` when the person
/// said no.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Redirect {
    pub state: Secret,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<Secret>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
