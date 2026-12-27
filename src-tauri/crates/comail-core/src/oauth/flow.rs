//! Authorization-code + PKCE flow. The redirect comes back through the
//! client's `RedirectListener` (localhost on desktop).
//! The browser is opened by the caller (Tauri layer) via the `open_url`
//! callback so this crate stays UI-free.

use crate::error::{CoreError, Result};
use crate::models::Provider;
use crate::oauth::providers::{OAuthClient, for_provider};
use crate::oauth::tokens::post_form;
use base64::Engine;
use sha2::Digest;

pub struct OAuthOutcome {
    pub email: String,
    /// The account holder's name from the id_token (`profile` scope), used as
    /// the default sender name. None when the provider leaves it out.
    pub name: Option<String>,
    pub access_token: String,
    pub expires_in: Option<i64>,
    pub refresh_token: Option<String>,
}

pub(crate) fn random_string(len: usize) -> String {
    use rand::Rng;
    let mut rng = rand::rng();
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
    (0..len)
        .map(|_| CHARS[rng.random_range(0..CHARS.len())] as char)
        .collect()
}

#[derive(serde::Deserialize)]
struct ExchangeResponse {
    access_token: String,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
}

fn id_token_claims(id_token: &str) -> Option<serde_json::Value> {
    let payload = id_token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn claim(claims: &serde_json::Value, key: &str) -> Option<String> {
    claims[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub async fn authorize(
    client: &OAuthClient,
    provider: Provider,
    open_url: impl FnOnce(String) + Send,
) -> Result<OAuthOutcome> {
    authorize_with(client, provider, &[], None, open_url).await
}

/// Like `authorize` but with additional scopes (incremental consent, e.g.
/// Google Calendar) and a login hint so re-consent lands on the right account.
pub async fn authorize_with(
    client: &OAuthClient,
    provider: Provider,
    extra_scopes: &[&str],
    login_hint: Option<&str>,
    open_url: impl FnOnce(String) + Send,
) -> Result<OAuthOutcome> {
    authorize_full(client, provider, extra_scopes, login_hint, false, open_url).await
}

/// Like `authorize_with`, and `signup` opens the provider's create-account
/// page instead of sign-in (`screen_hint=signup`; only Emayler honours it).
pub async fn authorize_full(
    client: &OAuthClient,
    provider: Provider,
    extra_scopes: &[&str],
    login_hint: Option<&str>,
    signup: bool,
    open_url: impl FnOnce(String) + Send,
) -> Result<OAuthOutcome> {
    let cfg = for_provider(provider)
        .ok_or_else(|| CoreError::Auth("provider does not use oauth".into()))?;
    let (client_id, client_secret) = client.resolve_credentials(provider)?;

    let verifier = random_string(64);
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(sha2::Sha256::digest(verifier.as_bytes()));
    let state = random_string(32);

    let redirect = client.redirects.listen(&state).await?;
    // On desktop all providers use the same `http://localhost:{port}/` redirect. Using the
    // `localhost` hostname (not the 127.0.0.1 literal) matches the redirect URI
    // registered for desktop OAuth clients and lets Microsoft ignore the random
    // port (a 127.0.0.1 redirect must match the registered URI exactly, port
    // included, so it fails with AADSTS50011). The loopback server listens on
    // both IPv4 and IPv6 loopback so `localhost` reaches it either way.
    let redirect_uri = redirect.redirect_uri();

    let mut scopes = cfg.scopes.join(" ");
    for extra in extra_scopes {
        if !scopes.contains(extra) {
            scopes.push(' ');
            scopes.push_str(extra);
        }
    }
    let mut auth_url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        cfg.auth_url,
        urlencode(&client_id),
        urlencode(&redirect_uri),
        urlencode(&scopes),
        urlencode(&state),
        urlencode(&challenge),
    );
    if provider == Provider::Gmail {
        auth_url.push_str("&access_type=offline&prompt=consent");
    }
    if signup && provider == Provider::Emayler {
        auth_url.push_str("&screen_hint=signup");
    }
    if let Some(hint) = login_hint {
        auth_url.push_str(&format!("&login_hint={}", urlencode(hint)));
    } else if provider == Provider::Microsoft {
        // Without a hint, an active Microsoft SSO session signs in silently as
        // whoever it belongs to - the user never sees a login page. Force the
        // account picker so signing in is an explicit, visible choice.
        auth_url.push_str("&prompt=select_account");
    }

    tracing::info!(
        ?provider,
        %redirect_uri,
        scopes = %scopes,
        "oauth: opening browser for sign-in"
    );
    open_url(auth_url);

    let code = redirect
        .wait_for_code(std::time::Duration::from_secs(300))
        .await
        .inspect_err(|e| tracing::warn!(?provider, error = %e, "oauth: no usable callback"))?;
    tracing::info!(?provider, "oauth: authorization code received");
    if code.state.as_deref() != Some(state.as_str()) {
        tracing::warn!(?provider, "oauth: state mismatch on callback");
        return Err(CoreError::Auth("oauth state mismatch".into()));
    }

    let mut form = vec![
        ("grant_type".to_string(), "authorization_code".to_string()),
        ("code".to_string(), code.code),
        ("redirect_uri".to_string(), redirect_uri),
        ("client_id".to_string(), client_id),
        ("code_verifier".to_string(), verifier),
    ];
    if let Some(cs) = client_secret {
        form.push(("client_secret".to_string(), cs));
    }
    // Microsoft issues single-resource access tokens. When the consent spans
    // more than one resource (e.g. the Graph Teams scope added at sign-in
    // alongside the outlook.office.com mail scopes), redeem the code
    // explicitly for the MAIL resource so the returned token's audience is
    // unambiguous. The refresh token stays multi-resource, so the extra
    // consented scopes are redeemed on demand later (see
    // `TokenProvider::access_token_for_scope`). Google has no such constraint
    // and is left to return a token covering every granted scope.
    if provider == Provider::Microsoft && !extra_scopes.is_empty() {
        form.push(("scope".to_string(), cfg.scopes.join(" ")));
    }

    let body = post_form(cfg.token_url, &form).await.inspect_err(
        |e| tracing::warn!(?provider, error = %e, "oauth: token endpoint unreachable"),
    )?;
    let tok: ExchangeResponse = serde_json::from_str(&body).map_err(|_| {
        // The error body is safe to log (no tokens are issued on failure) and
        // is usually the only clue to a misconfigured app registration.
        tracing::warn!(?provider, response = %body, "oauth: token exchange rejected");
        CoreError::Auth(format!("token exchange failed: {body}"))
    })?;
    tracing::info!(
        ?provider,
        has_refresh_token = tok.refresh_token.is_some(),
        expires_in = ?tok.expires_in,
        "oauth: token exchange succeeded"
    );

    if provider == Provider::Emayler {
        let mailbox = crate::oauth::emayler::fetch_mailbox(&tok.access_token)
            .await
            .inspect_err(|e| tracing::warn!(error = %e, "oauth: no Emayler mailbox to add"))?;
        return Ok(OAuthOutcome {
            email: mailbox.address,
            name: mailbox.display_name,
            access_token: tok.access_token,
            expires_in: tok.expires_in,
            refresh_token: tok.refresh_token,
        });
    }

    let claims = tok.id_token.as_deref().and_then(id_token_claims);
    let email = claims
        .as_ref()
        .and_then(|c| claim(c, "email"))
        .ok_or_else(|| CoreError::Auth("could not determine account email".into()))?;
    let name = claims.as_ref().and_then(|c| claim(c, "name"));

    Ok(OAuthOutcome {
        email,
        name,
        access_token: tok.access_token,
        expires_in: tok.expires_in,
        refresh_token: tok.refresh_token,
    })
}

fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id_token(claims: serde_json::Value) -> String {
        let enc = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        format!("h.{}.sig", enc.encode(claims.to_string()))
    }

    #[test]
    fn reads_email_and_name_claims() {
        let c = id_token_claims(&id_token(serde_json::json!({
            "email": "ann@example.com",
            "name": "  Ann Lee - Acme Support ",
        })))
        .unwrap();
        assert_eq!(claim(&c, "email").as_deref(), Some("ann@example.com"));
        assert_eq!(claim(&c, "name").as_deref(), Some("Ann Lee - Acme Support"));
    }

    #[test]
    fn missing_or_blank_name_is_none() {
        let c = id_token_claims(&id_token(
            serde_json::json!({ "email": "a@b.c", "name": " " }),
        ))
        .unwrap();
        assert_eq!(claim(&c, "name"), None);
        let c = id_token_claims(&id_token(serde_json::json!({ "email": "a@b.c" }))).unwrap();
        assert_eq!(claim(&c, "name"), None);
        assert!(id_token_claims("not-a-jwt").is_none());
    }
}
