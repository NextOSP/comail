//! SMTP sending via lettre, with password or XOAUTH2 auth.

use crate::error::{CoreError, Result};
use crate::models::AccountConfig;
use lettre::address::Envelope;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{AsyncSmtpConnection, Tls};
use lettre::transport::smtp::commands::{Data, Mail, Rcpt};
use lettre::transport::smtp::extension::{ClientId, Extension, MailBodyParameter, MailParameter};
use lettre::{Executor, Tokio1Executor};
use std::error::Error as _;
use std::io::ErrorKind;
use tokio::time::{Duration, timeout};

const TIMEOUT: Duration = Duration::from_secs(60);

pub enum SmtpAuth {
    Password(String),
    XOAuth2(String),
}

fn tls_config(cfg: &AccountConfig) -> Result<Tls> {
    use lettre::transport::smtp::client::{Certificate, CertificateStore, TlsParameters};

    let mut params = TlsParameters::builder(cfg.smtp_host.clone());
    if let Some(pem) = &cfg.trusted_certificate {
        params = params.certificate_store(CertificateStore::None);
        for cert in crate::mail_tls::certificates(pem)? {
            params = params.add_root_certificate(
                Certificate::from_der(cert.as_ref().to_vec())
                    .map_err(|_| CoreError::Tls("invalid trust certificate".into()))?,
            );
        }
    } else if crate::imap::tls_insecure() {
        params = params
            .dangerous_accept_invalid_certs(true)
            .dangerous_accept_invalid_hostnames(true);
    }
    // Enabling lettre's native backend must not change existing accounts.
    let params = if cfg.trusted_certificate.is_some() {
        params.build_native()
    } else {
        params.build_rustls()
    }
    .map_err(|e| CoreError::Smtp(e.to_string()))?;
    Ok(if cfg.smtp_port == 465 {
        Tls::Wrapper(params)
    } else {
        Tls::Required(params)
    })
}

/// Only failures before message bytes are sent can be retried as offline.
fn preflight_error(err: lettre::transport::smtp::Error) -> CoreError {
    if err.is_permanent() {
        return CoreError::ActionRejected(err.to_string());
    }
    // DNS failures can have an OS-specific I/O kind. Keep invalid input,
    // permission errors and invalid TLS data visible as configuration failures.
    let network_unavailable = err
        .source()
        .and_then(|source| source.downcast_ref::<std::io::Error>())
        .is_some_and(|io| {
            !matches!(
                io.kind(),
                ErrorKind::InvalidInput
                    | ErrorKind::InvalidData
                    | ErrorKind::PermissionDenied
                    | ErrorKind::Unsupported
            )
        });
    if network_unavailable {
        CoreError::Network(err.to_string())
    } else {
        CoreError::Smtp(err.to_string())
    }
}

pub(crate) async fn connect(cfg: &AccountConfig, auth: &SmtpAuth) -> Result<AsyncSmtpConnection> {
    let tls = tls_config(cfg)?;
    let mut connection = timeout(
        TIMEOUT,
        Tokio1Executor::connect(
            &cfg.smtp_host,
            cfg.smtp_port,
            Some(TIMEOUT),
            &ClientId::default(),
            &tls,
        ),
    )
    .await
    .map_err(|_| CoreError::Network("SMTP connection timed out".into()))?
    .map_err(preflight_error)?;
    let (secret, mechanisms): (&String, &[Mechanism]) = match auth {
        SmtpAuth::Password(secret) => (secret, &[Mechanism::Plain, Mechanism::Login]),
        SmtpAuth::XOAuth2(secret) => (secret, &[Mechanism::Xoauth2]),
    };
    timeout(
        TIMEOUT,
        connection.auth(
            mechanisms,
            &Credentials::new(cfg.username.clone(), secret.clone()),
        ),
    )
    .await
    .map_err(|_| CoreError::Network("SMTP authentication timed out".into()))?
    .map_err(|err| {
        if err.is_permanent() || err.is_client() {
            CoreError::Auth(format!("smtp auth: {err}"))
        } else {
            preflight_error(err)
        }
    })?;
    Ok(connection)
}

pub(crate) fn envelope(from: &str, recipients: &[String]) -> Result<Envelope> {
    let from_addr = from
        .parse()
        .map_err(|e| CoreError::Smtp(format!("bad from address: {e}")))?;
    let mut tos = Vec::with_capacity(recipients.len());
    for r in recipients {
        tos.push(
            r.parse()
                .map_err(|e| CoreError::Smtp(format!("bad recipient {r}: {e}")))?,
        );
    }
    Envelope::new(Some(from_addr), tos).map_err(|e| CoreError::Smtp(e.to_string()))
}

/// Negotiate the envelope before the caller commits to sending message bytes.
pub(crate) async fn prepare(
    connection: &mut AsyncSmtpConnection,
    envelope: &Envelope,
    raw: &[u8],
) -> Result<()> {
    let mut options = Vec::new();
    if envelope
        .from()
        .into_iter()
        .chain(envelope.to())
        .any(|address| {
            let address: &str = address.as_ref();
            !address.is_ascii()
        })
    {
        if !connection
            .server_info()
            .supports_feature(Extension::SmtpUtfEight)
        {
            return Err(CoreError::ActionRejected("SMTPUTF8 is unavailable".into()));
        }
        options.push(MailParameter::SmtpUtfEight);
    }
    if !raw.is_ascii() {
        if !connection
            .server_info()
            .supports_feature(Extension::EightBitMime)
        {
            return Err(CoreError::ActionRejected("8BITMIME is unavailable".into()));
        }
        options.push(MailParameter::Body(MailBodyParameter::EightBitMime));
    }
    timeout(TIMEOUT, async {
        connection
            .command(Mail::new(envelope.from().cloned(), options))
            .await?;
        for recipient in envelope.to() {
            connection
                .command(Rcpt::new(recipient.clone(), vec![]))
                .await?;
        }
        connection.command(Data).await
    })
    .await
    .map_err(|_| CoreError::Network("SMTP envelope negotiation timed out".into()))?
    .map_err(preflight_error)
    .and_then(|response| {
        if response.has_code(354) {
            Ok(())
        } else {
            Err(CoreError::Smtp(
                "unexpected reply to SMTP DATA command".into(),
            ))
        }
    })
}

pub(crate) enum DispatchError {
    Rejected(CoreError),
    Unconfirmed(CoreError),
}

fn upload_timeout(bytes: usize) -> Duration {
    // Allow slow uploads alongside the time reserved for the relay's final reply.
    TIMEOUT + Duration::from_secs((bytes as u64).div_ceil(8 * 1024))
}

pub(crate) async fn dispatch(
    connection: &mut AsyncSmtpConnection,
    raw: &[u8],
) -> std::result::Result<(), DispatchError> {
    match timeout(upload_timeout(raw.len()), connection.message(raw)).await {
        Ok(Ok(response)) if response.has_code(250) => Ok(()),
        Ok(Ok(_)) => Err(DispatchError::Unconfirmed(CoreError::Smtp(
            "unexpected final SMTP reply".into(),
        ))),
        Ok(Err(error)) if error.is_permanent() => Err(DispatchError::Rejected(
            CoreError::ActionRejected(error.to_string()),
        )),
        Ok(Err(error)) if error.is_transient() => {
            Err(DispatchError::Rejected(CoreError::Smtp(error.to_string())))
        }
        Ok(Err(error)) => Err(DispatchError::Unconfirmed(CoreError::Smtp(
            error.to_string(),
        ))),
        Err(_) => Err(DispatchError::Unconfirmed(CoreError::Smtp(
            "SMTP dispatch timed out".into(),
        ))),
    }
}

/// Send a fully built RFC 5322 message outside the draft queue.
pub async fn send_raw(
    cfg: &AccountConfig,
    auth: &SmtpAuth,
    from: &str,
    recipients: &[String],
    raw: &[u8],
) -> Result<()> {
    let envelope = envelope(from, recipients)?;
    let mut connection = connect(cfg, auth).await?;
    prepare(&mut connection, &envelope, raw).await?;
    dispatch(&mut connection, raw)
        .await
        .map_err(|error| match error {
            DispatchError::Rejected(error) | DispatchError::Unconfirmed(error) => error,
        })
}

pub async fn test_connection(cfg: &AccountConfig, auth: &SmtpAuth) -> Result<()> {
    let mut connection = connect(cfg, auth).await?;
    if timeout(TIMEOUT, connection.test_connected())
        .await
        .unwrap_or(false)
    {
        // lettre's abort sends QUIT on a healthy connection, then shuts down
        // the encrypted stream. The authenticated NOOP already proved access.
        let _ = timeout(Duration::from_secs(2), connection.abort()).await;
        Ok(())
    } else {
        Err(CoreError::Smtp("connection test failed".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    #[test]
    fn large_messages_can_take_longer_than_the_handshake_timeout() {
        assert_eq!(upload_timeout(0), TIMEOUT);
        let twenty_mib = 20 * 1024 * 1024;
        let slow_upload = Duration::from_secs(20 * 1024 * 1024 * 8 / 1_000_000);
        assert!(upload_timeout(twenty_mib) >= slow_upload + TIMEOUT);
    }

    #[tokio::test]
    async fn final_reply_distinguishes_acceptance_rejection_and_lost_confirmation() {
        for (reply, expected) in [
            (Some("250 accepted\r\n"), "accepted"),
            (Some("451 retry later\r\n"), "rejected"),
            (Some("554 transaction failed\r\n"), "permanent"),
            (None, "unconfirmed"),
            (None, "preflight"),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let peer = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let mut conn = BufReader::new(stream);
                conn.get_mut()
                    .write_all(b"220 synthetic relay\r\n")
                    .await
                    .unwrap();
                for (command, response) in [
                    ("EHLO ", "250 synthetic relay\r\n"),
                    ("MAIL FROM:", "250 ok\r\n"),
                    ("RCPT TO:", "250 ok\r\n"),
                    ("DATA", "354 send data\r\n"),
                ] {
                    let mut line = String::new();
                    conn.read_line(&mut line).await.unwrap();
                    assert!(line.starts_with(command), "{line:?}");
                    if command == "DATA" && expected == "preflight" {
                        return;
                    }
                    conn.get_mut().write_all(response.as_bytes()).await.unwrap();
                }
                let mut lines = conn.lines();
                let mut received = false;
                while let Some(line) = lines.next_line().await.unwrap() {
                    received |= line == "Synthetic mail";
                    if line == "." {
                        break;
                    }
                }
                assert!(received);
                if let Some(reply) = reply {
                    lines
                        .get_mut()
                        .get_mut()
                        .write_all(reply.as_bytes())
                        .await
                        .unwrap();
                }
            });
            let mut conn = AsyncSmtpConnection::connect_tokio1(
                address,
                Some(TIMEOUT),
                &ClientId::default(),
                None,
                None,
            )
            .await
            .unwrap();
            let envelope = envelope("from@example.test", &["to@example.test".into()]).unwrap();
            let raw = b"Subject: Test\r\n\r\nSynthetic mail";
            let prepared = prepare(&mut conn, &envelope, raw).await;
            if expected == "preflight" {
                assert!(prepared.is_err());
                peer.await.unwrap();
                continue;
            }
            prepared.unwrap();
            let actual = match dispatch(&mut conn, raw).await {
                Ok(()) => "accepted",
                Err(DispatchError::Rejected(CoreError::ActionRejected(_))) => "permanent",
                Err(DispatchError::Rejected(_)) => "rejected",
                Err(DispatchError::Unconfirmed(_)) => "unconfirmed",
            };
            assert_eq!(actual, expected);
            peer.await.unwrap();
        }
    }
}
