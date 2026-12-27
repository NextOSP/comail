use crate::error::{CoreError, Result};
use crate::models::Provider;
use crate::oauth::loopback::{Loopback, RedirectListener};

/// Incremental-consent scope for Google Calendar (CalDAV access). Not in
/// the default GOOGLE scopes: mail-only accounts should not be asked for it.
pub const GOOGLE_CALENDAR_SCOPE: &str = "https://www.googleapis.com/auth/calendar";

/// Incremental-consent scope (Microsoft Graph) for creating Teams meetings.
/// Kept out of the default MICROSOFT scopes: those all target
/// `outlook.office.com`, and Microsoft issues a single-resource access token,
/// so mixing a `graph.microsoft.com` scope into the mail token would break the
/// IMAP/SMTP audience. It is consented separately and redeemed for its own
/// Graph-audience token (see `TokenProvider::access_token_for_scope`).
pub const MS_ONLINE_MEETINGS_SCOPE: &str = "https://graph.microsoft.com/OnlineMeetings.ReadWrite";

/// Incremental-consent scope (Microsoft Graph) for writing events into the
/// user's Outlook / Microsoft 365 calendar, so events created in the app show
/// up in Outlook and Teams. Same single-resource caveat as the meetings scope.
pub const MS_CALENDARS_SCOPE: &str = "https://graph.microsoft.com/Calendars.ReadWrite";

/// Incremental-consent scope (Microsoft Graph) for colleagues' photos from the
/// organization directory (`/users/{email}/photo`). Users can usually grant it
/// themselves; an organization may also have granted it for everyone.
pub const MS_USER_READ_BASIC_SCOPE: &str = "https://graph.microsoft.com/User.ReadBasic.All";
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

pub struct OAuthProviderConfig {
    pub auth_url: &'static str,
    pub token_url: &'static str,
    pub scopes: &'static [&'static str],
    /// Env var names let users supply their own app registrations.
    pub client_id_env: &'static str,
    pub client_secret_env: &'static str,
    /// A public client ID shipped with the app, used when the user has not
    /// configured their own. Only for providers that register Slim Email as a
    /// first-class app (no bring-your-own registration needed).
    pub default_client_id: Option<&'static str>,
}

pub const GOOGLE: OAuthProviderConfig = OAuthProviderConfig {
    auth_url: "https://accounts.google.com/o/oauth2/v2/auth",
    token_url: "https://oauth2.googleapis.com/token",
    // mail.google.com is the only scope Google accepts for IMAP/SMTP XOAUTH2.
    // `profile` adds the user's name to the id_token, used as the sender name.
    scopes: &["https://mail.google.com/", "openid", "email", "profile"],
    client_id_env: "COMAIL_GOOGLE_CLIENT_ID",
    client_secret_env: "COMAIL_GOOGLE_CLIENT_SECRET",
    default_client_id: None,
};

pub const MICROSOFT: OAuthProviderConfig = OAuthProviderConfig {
    auth_url: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
    token_url: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
    scopes: &[
        "https://outlook.office.com/IMAP.AccessAsUser.All",
        "https://outlook.office.com/SMTP.Send",
        "offline_access",
        "openid",
        "email",
        "profile",
    ],
    client_id_env: "COMAIL_MS_CLIENT_ID",
    client_secret_env: "COMAIL_MS_CLIENT_SECRET",
    default_client_id: None,
};

/// Emayler (custom-domain email hosting). Slim Email is a registered public
/// client, so users sign in or create an account with no setup. PKCE, no
/// secret. The mailbox address comes from `/v1/oauth/mail-config`, not the
/// login identity (see `oauth::emayler`).
pub const EMAYLER: OAuthProviderConfig = OAuthProviderConfig {
    auth_url: "https://app.emayler.com/oauth/authorize",
    token_url: "https://api.emayler.com/v1/oauth/token",
    scopes: &["mail:config", "mail:imap", "mail:smtp"],
    client_id_env: "COMAIL_EMAYLER_CLIENT_ID",
    client_secret_env: "COMAIL_EMAYLER_CLIENT_SECRET",
    default_client_id: Some("oac_01KCC0MA100000000000000001"),
};

pub fn for_provider(p: Provider) -> Option<&'static OAuthProviderConfig> {
    match p {
        Provider::Gmail => Some(&GOOGLE),
        Provider::Microsoft => Some(&MICROSOFT),
        Provider::Emayler => Some(&EMAYLER),
        Provider::Imap => None,
    }
}

type AppRegistrations = HashMap<Provider, (String, Option<String>)>;

/// One Core's OAuth setup: the app registrations its user entered in Settings,
/// and how the browser's redirect gets back to it.
#[derive(Clone)]
pub struct OAuthClient {
    /// Refreshed on startup and whenever settings change; env vars still take
    /// precedence at resolve time.
    configured: Arc<RwLock<AppRegistrations>>,
    pub(crate) redirects: Arc<dyn RedirectListener>,
}

impl Default for OAuthClient {
    fn default() -> Self {
        Self::new(Arc::new(Loopback))
    }
}

impl OAuthClient {
    pub fn new(redirects: Arc<dyn RedirectListener>) -> Self {
        Self {
            configured: Arc::default(),
            redirects,
        }
    }

    pub fn set_configured(&self, provider: Provider, client_id: &str, client_secret: &str) {
        let mut map = self.configured.write().unwrap();
        let id = client_id.trim();
        if id.is_empty() {
            map.remove(&provider);
        } else {
            let secret = Some(client_secret.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            map.insert(provider, (id.to_string(), secret));
        }
    }

    /// (client_id, client_secret) for an OAuth provider: env vars first,
    /// then the values configured in Settings.
    pub fn resolve_credentials(&self, provider: Provider) -> Result<(String, Option<String>)> {
        let cfg = for_provider(provider)
            .ok_or_else(|| CoreError::Auth("provider does not use oauth".into()))?;
        if let Ok(id) = std::env::var(cfg.client_id_env) {
            return Ok((id, std::env::var(cfg.client_secret_env).ok()));
        }
        if let Some(entry) = self.configured.read().unwrap().get(&provider) {
            return Ok(entry.clone());
        }
        if let Some(id) = cfg.default_client_id {
            return Ok((id.to_string(), None));
        }
        Err(CoreError::Auth(format!(
            "no OAuth app configured for {}: add a client ID in Settings → Accounts, or set {}",
            provider.as_str(),
            cfg.client_id_env
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_uses_configured_values_and_clears() {
        let apps = OAuthClient::default();
        // Microsoft: no env vars set in the test environment.
        apps.set_configured(Provider::Microsoft, "  ms-id  ", "");
        let (id, secret) = apps.resolve_credentials(Provider::Microsoft).unwrap();
        assert_eq!(id, "ms-id");
        assert_eq!(secret, None);

        apps.set_configured(Provider::Microsoft, "ms-id", "  s3cret ");
        let (_, secret) = apps.resolve_credentials(Provider::Microsoft).unwrap();
        assert_eq!(secret.as_deref(), Some("s3cret"));

        // Empty id clears the registration entirely.
        apps.set_configured(Provider::Microsoft, "", "whatever");
        assert!(apps.resolve_credentials(Provider::Microsoft).is_err());
    }

    #[test]
    fn emayler_uses_the_built_in_public_client() {
        let apps = OAuthClient::default();
        let (id, secret) = apps.resolve_credentials(Provider::Emayler).unwrap();
        assert_eq!(Some(id.as_str()), EMAYLER.default_client_id);
        assert_eq!(secret, None);
    }

    #[test]
    fn resolve_rejects_non_oauth_provider() {
        let apps = OAuthClient::default();
        assert!(apps.resolve_credentials(Provider::Imap).is_err());
    }
}
