//! Bounded IMAP transport and transient MIME correlation. Never log protocol data.

pub(crate) mod literal_limit;

use crate::integrations::mailbox::literal_limit::Limited;
use crate::integrations::mailbox::literal_limit::MAX_MESSAGE;
use crate::outbound::Policy;
use async_imap::imap_proto::{AttributeValue, MailboxDatum, Response, Status};
use ruphish_application::integrations::work::MailboxConfig as Config;
use std::{collections::BTreeSet, sync::Arc};
use tokio_rustls::rustls;

// Skip identity/trust checks only; still verify possession of the certificate key.
#[derive(Debug)]
struct UnverifiedServer;
impl rustls::client::danger::ServerCertVerifier for UnverifiedServer {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            signature,
            &rustls::crypto::aws_lc_rs::default_provider().signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            signature,
            &rustls::crypto::aws_lc_rs::default_provider().signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::aws_lc_rs::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
type Session = async_imap::Session<Limited<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>>;
pub(crate) async fn connect(
    policy: &Policy,
    c: &Config,
) -> Result<(Session, async_imap::types::Mailbox), &'static str> {
    connect_checked(policy, c, async { Ok(()) }).await
}
pub(crate) async fn connect_checked(
    policy: &Policy,
    c: &Config,
    authorize: impl std::future::Future<Output = Result<(), &'static str>>,
) -> Result<(Session, async_imap::types::Mailbox), &'static str> {
    let addresses = policy
        .resolve(&c.host, c.port)
        .await
        .map_err(|_| "mailbox_destination_denied")?;
    let mut socket = None;
    for address in addresses {
        if let Ok(Ok(s)) = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            tokio::net::TcpStream::connect(address),
        )
        .await
        {
            socket = Some(s);
            break;
        }
    }
    let socket = socket.ok_or("mailbox_unreachable")?;
    let socket = if c.tls {
        socket
    } else {
        let mut client = async_imap::Client::new(Limited::new(socket));
        client
            .read_response()
            .await
            .map_err(|_| "mailbox_protocol_error")?
            .ok_or("mailbox_protocol_error")?;
        client
            .run_command_and_check_ok("STARTTLS", None)
            .await
            .map_err(|_| "mailbox_tls_required")?;
        client.into_inner().into_inner()
    };
    let mut roots = tokio_rustls::rustls::RootCertStore::from_iter(
        webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
    );
    for certificate in rustls_native_certs::load_native_certs().certs {
        roots
            .add(certificate)
            .map_err(|_| "mailbox_invalid_trust_store")?;
    }
    let mut config = tokio_rustls::rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| "mailbox_tls_failed")?
    .with_root_certificates(roots)
    .with_no_client_auth();
    if c.ignore_cert_errors {
        config
            .dangerous()
            .set_certificate_verifier(Arc::new(UnverifiedServer));
    }
    let name = tokio_rustls::rustls::pki_types::ServerName::try_from(c.host.clone())
        .map_err(|_| "mailbox_invalid_host")?;
    let tls = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(name, socket)
        .await
        .map_err(|_| "mailbox_tls_failed")?;
    let mut client = async_imap::Client::new(Limited::new(tls));
    if c.tls {
        client
            .read_response()
            .await
            .map_err(|_| "mailbox_protocol_error")?
            .ok_or("mailbox_protocol_error")?;
    }
    // An edit committed during DNS/TLS setup wins before credentials are sent.
    // Once authorized, authentication may already be in flight when another edit commits.
    authorize.await?;
    let mut session = client
        .login(&c.username, &c.password)
        .await
        .map_err(|_| "mailbox_authentication_failed")?;
    let mailbox = session
        .select(&c.folder)
        .await
        .map_err(|_| "mailbox_folder_unavailable")?;
    Ok((session, mailbox))
}
pub(crate) async fn validate(policy: &Policy, c: &Config) -> Result<(), &'static str> {
    let (mut s, _) = connect(policy, c).await?;
    s.logout().await.map_err(|_| "mailbox_protocol_error")?;
    Ok(())
}

/// Scan bounded decoded text and nested email parts; never fetch referenced URLs.
pub(crate) fn identify(bytes: &[u8], restrict: &str) -> Result<(String, String), &'static str> {
    if bytes.len() > MAX_MESSAGE {
        return Err("mailbox_message_too_large");
    }
    let message = mail_parser::MessageParser::default()
        .parse(bytes)
        .ok_or("mailbox_invalid_message")?;
    if !restrict.is_empty() {
        let allowed = message.from().is_some_and(|a| {
            a.mailboxes().any(|a| {
                a.address()
                    .and_then(|s| s.rsplit_once('@'))
                    .is_some_and(|(_, d)| d.eq_ignore_ascii_case(restrict))
            })
        });
        if !allowed {
            return Err("mailbox_sender_filtered");
        }
    }
    let mut candidates = BTreeSet::new();
    let mut budget = ScanBudget {
        parts: 0,
        bytes: 4 * MAX_MESSAGE,
        attempts: 256,
    };
    scan(message.root(), 0, &mut budget, &mut candidates)?;
    if candidates.len() != 1 {
        return Err(if candidates.is_empty() {
            "mailbox_unmatched"
        } else {
            "mailbox_ambiguous"
        });
    }
    candidates.into_iter().next().ok_or("mailbox_unmatched")
}
// Shared across nested MIME parts, including URL suffixes without any valid RID.
struct ScanBudget {
    parts: usize,
    bytes: usize,
    attempts: usize,
}
fn scan(
    m: mail_parser::MessageRef<'_>,
    depth: usize,
    budget: &mut ScanBudget,
    found: &mut BTreeSet<(String, String)>,
) -> Result<(), &'static str> {
    if depth > 8 {
        return Err("mailbox_nesting_limit");
    }
    for part in m.parts() {
        budget.parts += 1;
        if budget.parts > 256 {
            return Err("mailbox_part_limit");
        }
        match part.kind() {
            mail_parser::PartKind::Text | mail_parser::PartKind::Html => {
                let t = part.text().ok_or("mailbox_invalid_message")?;
                let mut decoded = t.replace("&amp;", "&");
                for _ in 0..3 {
                    let next = percent_encoding::percent_decode_str(&decoded)
                        .decode_utf8_lossy()
                        .into_owned();
                    if next == decoded {
                        break;
                    }
                    decoded = next;
                }
                // Wrapped security URLs may contain an encoded original URL as a query value.
                for token in decoded
                    .split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
                {
                    for (start, _) in token.match_indices("http") {
                        let candidate = token[start..].trim_end_matches(['.', ',', ')', ']', ';']);
                        budget.attempts =
                            budget.attempts.checked_sub(1).ok_or("mailbox_scan_limit")?;
                        budget.bytes = budget
                            .bytes
                            .checked_sub(candidate.len())
                            .ok_or("mailbox_scan_limit")?;
                        if let Ok(url) = url::Url::parse(candidate) {
                            let Ok(origin) = ruphish_domain::domains::origin(candidate, true)
                            else {
                                continue;
                            };
                            for (key, value) in url.query_pairs() {
                                if key == "rid"
                                    && !value.is_empty()
                                    && value.len() <= 128
                                    && value
                                        .bytes()
                                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                                {
                                    found.insert((value.into_owned(), origin.value.clone()));
                                    if found.len() > 16 {
                                        return Err("mailbox_identifier_limit");
                                    }
                                }
                            }
                        }
                    }
                }
            }
            mail_parser::PartKind::Message(child) => scan(child, depth + 1, budget, found)?,
            mail_parser::PartKind::Binary | mail_parser::PartKind::InlineBinary
                if part
                    .attachment_name()
                    .is_some_and(|name| name.to_ascii_lowercase().ends_with(".eml")) =>
            {
                let bytes = part.decoded();
                let child = mail_parser::MessageParser::default()
                    .parse(bytes.as_ref())
                    .ok_or("mailbox_invalid_message")?;
                scan(child.root(), depth + 1, budget, found)?;
            }
            _ => {}
        }
    }
    Ok(())
}
/// Use the parser's typed responses, but explicitly verify tagged completion.
/// async-imap 0.12's streaming FETCH/SEARCH helpers discard the final NO/BAD status.
async fn checked_command(
    session: &mut Session,
    command: String,
    mut observe: impl FnMut(&Response<'_>) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let expected = session
        .run_command(command)
        .await
        .map_err(|_| "mailbox_command_failed")?;
    loop {
        let response = session
            .read_response()
            .await
            .map_err(|_| "mailbox_protocol_error")?
            .ok_or("mailbox_disconnected")?;
        match response.parsed() {
            Response::Done { tag, status, .. } if tag == &expected => {
                return if *status == Status::Ok {
                    Ok(())
                } else {
                    Err("mailbox_command_rejected")
                };
            }
            Response::Done { .. } => return Err("mailbox_protocol_error"),
            value => observe(value)?,
        }
    }
}
pub(crate) async fn search(
    session: &mut Session,
    first: u32,
    last: u32,
) -> Result<Vec<u32>, &'static str> {
    search_command(
        session,
        first,
        last,
        format!("UID SEARCH UID {first}:{last}"),
    )
    .await
}

/// IMAP SINCE compares calendar dates without time zones. Include the preceding
/// UTC date so even an extreme INTERNALDATE offset cannot hide an eligible arrival.
/// The SELECT UIDNEXT snapshot bounds discovery; later arrivals remain above the cursor.
pub(crate) async fn initial_uid(
    session: &mut Session,
    since: &str,
    next: u32,
) -> Result<u32, &'static str> {
    let stamp =
        ruphish_application::datetime::parse_stored(since).map_err(|_| "mailbox_storage_failed")?;
    let date = ruphish_application::datetime::from_seconds(stamp.as_second().saturating_sub(86400))
        .map_err(|_| "mailbox_storage_failed")?
        .to_zoned_datetime(
            ruphish_application::datetime::named_zone("UTC")
                .map_err(|_| "mailbox_storage_failed")?,
        )
        .strftime("%d-%b-%Y")
        .to_string();
    let last = next - 1;
    Ok(search_command(
        session,
        1,
        last,
        format!("UID SEARCH UID 1:{last} SINCE {date}"),
    )
    .await?
    .into_iter()
    .next()
    .unwrap_or(next))
}

async fn search_command(
    session: &mut Session,
    first: u32,
    last: u32,
    command: String,
) -> Result<Vec<u32>, &'static str> {
    let mut result = std::collections::BTreeSet::new();
    checked_command(session, command, |response| {
        if let Response::MailboxData(MailboxDatum::Search(ids)) = response {
            for id in ids {
                if (first..=last).contains(id) {
                    result.insert(*id);
                }
                if result.len() > 25 {
                    result.pop_last();
                }
            }
        }
        Ok(())
    })
    .await?;
    Ok(result.into_iter().collect())
}
pub(crate) async fn fetch(session: &mut Session, uid: u32) -> Result<Vec<u8>, &'static str> {
    let mut size = None;
    checked_command(
        session,
        format!("UID FETCH {uid} (UID RFC822.SIZE)"),
        |response| {
            if let Response::Fetch(_, attributes) = response
                && attributes
                    .iter()
                    .any(|a| matches!(a, AttributeValue::Uid(id) if *id == uid))
            {
                size = attributes.iter().find_map(|a| {
                    if let AttributeValue::Rfc822Size(size) = a {
                        Some(*size)
                    } else {
                        None
                    }
                });
            }
            Ok(())
        },
    )
    .await?;
    if size.ok_or("mailbox_message_missing")? as usize > MAX_MESSAGE {
        return Err("mailbox_message_too_large");
    }
    let mut body = None;
    checked_command(
        session,
        format!("UID FETCH {uid} (UID BODY.PEEK[])"),
        |response| {
            if let Response::Fetch(_, attributes) = response
                && attributes
                    .iter()
                    .any(|a| matches!(a, AttributeValue::Uid(id) if *id == uid))
            {
                for attribute in attributes {
                    if let AttributeValue::BodySection {
                        section: None,
                        data: Some(bytes),
                        ..
                    } = attribute
                    {
                        if body.is_some() {
                            return Err("mailbox_protocol_error");
                        }
                        body = Some(bytes.to_vec());
                    }
                }
            }
            Ok(())
        },
    )
    .await?;
    body.ok_or("mailbox_message_missing")
}
pub(crate) async fn acknowledge(
    s: &mut Session,
    uid: u32,
    delete: bool,
) -> Result<(), &'static str> {
    if delete {
        let caps = s
            .capabilities()
            .await
            .map_err(|_| "mailbox_acknowledgement_failed")?;
        if !caps.has_str("UIDPLUS") {
            return Err("mailbox_safe_delete_unavailable");
        }
    }
    let flags = if delete {
        "+FLAGS.SILENT (\\Seen \\Deleted)"
    } else {
        "+FLAGS.SILENT (\\Seen)"
    };
    session_command(s, format!("UID STORE {uid} {flags}")).await?;
    if delete {
        session_command(s, format!("UID EXPUNGE {uid}")).await?;
    }
    Ok(())
}

async fn session_command(session: &mut Session, command: String) -> Result<(), &'static str> {
    session
        .run_command_and_check_ok(command)
        .await
        .map_err(|_| "mailbox_acknowledgement_failed")
}

#[cfg(test)]
mod tests {
    use crate::integrations::mailbox::identify;
    use base64::{Engine, engine::general_purpose::STANDARD};

    #[test]
    fn encoded_forwarded_reports_preserve_outer_sender_filtering() {
        let original = b"From: training@other.test\r\nContent-Type: text/plain\r\n\r\nhttps://training.test/?rid=abc123";
        for content_type in ["message/rfc822", "application/octet-stream"] {
            let message = format!(
                "From: Reporters: Employee <employee@example.test>;\r\nContent-Type: {content_type}\r\nContent-Disposition: attachment; filename=report.eml\r\nContent-Transfer-Encoding: base64\r\n\r\n{}",
                STANDARD.encode(original)
            );
            assert_eq!(
                identify(message.as_bytes(), "EXAMPLE.TEST"),
                Ok(("abc123".into(), "https://training.test".into()))
            );
            assert_eq!(
                identify(message.as_bytes(), "other.test"),
                Err("mailbox_sender_filtered")
            );
        }
    }

    #[test]
    fn forwarded_reports_keep_message_wide_part_and_nesting_limits() {
        let mut nested = "Subject: original\r\n\r\nhttps://training.test/?rid=abc123".to_owned();
        for _ in 0..8 {
            nested = format!("Content-Type: message/rfc822\r\n\r\n{nested}");
        }
        assert_eq!(
            identify(nested.as_bytes(), ""),
            Ok(("abc123".into(), "https://training.test".into()))
        );
        let too_deep = format!("Content-Type: message/rfc822\r\n\r\n{nested}");
        assert_eq!(
            identify(too_deep.as_bytes(), ""),
            Err("mailbox_nesting_limit")
        );

        // Root multipart + forwarded message + its text + 253 siblings = 256 parts.
        let mut parts = "Content-Type: multipart/mixed; boundary=report\r\n\r\n--report\r\nContent-Type: message/rfc822\r\n\r\nSubject: original\r\n\r\nhttps://training.test/?rid=abc123\r\n".to_owned();
        let sibling = "--report\r\nContent-Type: text/plain\r\n\r\nNo identifier\r\n";
        parts.push_str(&sibling.repeat(253));
        assert_eq!(
            identify(format!("{parts}--report--\r\n").as_bytes(), ""),
            Ok(("abc123".into(), "https://training.test".into()))
        );
        assert_eq!(
            identify(format!("{parts}{sibling}--report--\r\n").as_bytes(), ""),
            Err("mailbox_part_limit")
        );
    }

    #[test]
    fn report_origins_preserve_scheme_port_and_ip_and_normalize_dns() {
        for (link, expected) in [
            (
                "http://TRAINING.example.test.:80",
                "http://training.example.test",
            ),
            ("https://192.0.2.20:8443", "https://192.0.2.20:8443"),
            ("http://[2001:0db8::20]:8080", "http://[2001:db8::20]:8080"),
        ] {
            let message = format!(
                "From: user@example.test\r\nContent-Type: message/rfc822\r\n\r\nSubject: original\r\nContent-Type: text/html\r\n\r\n<a href=\"{link}/training?rid=abc123\">Link</a>"
            );
            assert_eq!(
                identify(message.as_bytes(), ""),
                Ok(("abc123".into(), expected.into()))
            );
        }
        for links in [
            "http://training.example.test/?rid=abc https://training.example.test/?rid=abc",
            "http://[::1]:8080/?rid=abc http://[::1]:8081/?rid=abc",
        ] {
            assert_eq!(
                identify(format!("Subject: report\r\n\r\n{links}").as_bytes(), ""),
                Err("mailbox_ambiguous")
            );
        }
        assert_eq!(
            identify(
                b"Subject: report\r\n\r\nhttp://user@training.example.test/?rid=abc",
                ""
            ),
            Err("mailbox_unmatched")
        );
    }
    #[test]
    fn overlapping_urls_consume_a_message_wide_budget_without_needing_a_rid() {
        let message = format!("Subject: report\r\n\r\n{}", "https://x/".repeat(2048));
        assert_eq!(identify(message.as_bytes(), ""), Err("mailbox_scan_limit"));
        let wrapped = b"Subject: wrapped\r\n\r\nhttps://filter.example.test/?url=https%3A%2F%2Ftraining.test%2F%3Frid%3Dabc123";
        assert_eq!(
            identify(wrapped, ""),
            Ok(("abc123".into(), "https://training.test".into()))
        );
    }
    #[test]
    fn mime_correlation_decodes_forwarded_messages_and_rejects_ambiguity() {
        let plain = b"From: User <employee@example.test>\r\nContent-Type: text/plain\r\n\r\nReported https://training.test/?rid=abc123\r\nhttps://training.test/track?rid=abc123";
        assert_eq!(
            identify(plain, "EXAMPLE.TEST"),
            Ok(("abc123".into(), "https://training.test".into()))
        );
        assert_eq!(
            identify(plain, "other.test"),
            Err("mailbox_sender_filtered")
        );
        let attachment = b"From: employee@example.test\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=report.EML\r\n\r\nFrom: training@example.test\r\n\r\nhttps://training.test/?rid=abc123";
        assert_eq!(
            identify(attachment, ""),
            Ok(("abc123".into(), "https://training.test".into()))
        );
        let nested = b"From: employee@example.test\r\nContent-Type: message/rfc822\r\n\r\nFrom: training@example.test\r\nContent-Type: text/html\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n<a href=3D=22https://training.test/?rid=3Dabc123=22>Report</a>";
        assert_eq!(
            identify(nested, ""),
            Ok(("abc123".into(), "https://training.test".into()))
        );
        assert_eq!(identify(b"Subject: ambiguous\r\n\r\nhttps://training.test/?rid=abc https://training.test/?rid=def", ""), Err("mailbox_ambiguous"));
        assert_eq!(
            identify(b"Subject: no correlation\r\n\r\npassword=PRIVATE-VALUE", ""),
            Err("mailbox_unmatched")
        );
    }
}
