//! Web Push notifications (RFC 8030/8291/8292) for installed PWAs, including iOS Home Screen apps.

use crate::App;
use crate::store::{PushSubscription, Store};
use anyhow::Result;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use p256::ecdsa::SigningKey;
use p256::elliptic_curve::Generate as _;
use sad_web_push::{
    ContentEncoding, SubscriptionInfo, Urgency, VapidSignatureBuilder, WebPushMessage,
    WebPushMessageBuilder,
};
use serde::Serialize;
use std::time::Duration;

/// VAPID keys stored once in the database's meta table. Private stays base64url raw, like
/// sad-web-push's `from_base64`; the public key is the uncompressed P-256 point browsers subscribe with.
#[derive(Debug, Clone)]
pub struct Vapid {
    pub private: String,
    pub public: String,
}

impl Vapid {
    fn new(private: String) -> Result<Self> {
        let public =
            URL_SAFE_NO_PAD.encode(VapidSignatureBuilder::from_base64_no_sub(&private)?.get_public_key());
        Ok(Vapid { private, public })
    }

    /// Creates the key pair on first use; every restart reuses the same one so subscriptions survive.
    pub fn load_or_create(store: &Store) -> Result<Self> {
        let private = match store.meta("vapid_private_key")? {
            Some(value) if !value.trim().is_empty() => value,
            _ => {
                let key = SigningKey::generate();
                let private = URL_SAFE_NO_PAD.encode(key.to_bytes());
                store.set_meta("vapid_private_key", &private)?;
                private
            }
        };
        Self::new(private)
    }
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub sent: usize,
    pub removed: usize,
    pub failed: usize,
}

#[derive(Serialize)]
struct Payload {
    title: String,
    body: String,
    url: String,
    priority: u8,
}

/// One notification's JSON, capped in UTF-8 bytes so encryption stays under RFC 8291's 3993-byte
/// aes128gcm plaintext limit with room for the title, URL and JSON fields.
fn payload(title: &str, message: &str, url: &str, priority: u8) -> Vec<u8> {
    const MAX_BODY_BYTES: usize = 3000;
    let body = if message.len() > MAX_BODY_BYTES {
        let mut cut = String::with_capacity(MAX_BODY_BYTES);
        for ch in message.chars() {
            if cut.len() + ch.len_utf8() > MAX_BODY_BYTES - '…'.len_utf8() {
                cut.push('…');
                break;
            }
            cut.push(ch);
        }
        cut
    } else {
        message.to_string()
    };
    serde_json::to_vec(&Payload {
        title: title.to_string(),
        body,
        url: url.to_string(),
        priority,
    })
    .expect("push payload is plain JSON")
}

fn click_url(app: &App, path: &str) -> String {
    let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
    match app.config.public_url.as_deref() {
        Some(base) if !base.trim().is_empty() => format!("{}{}", base.trim_end_matches('/'), path),
        _ => path,
    }
}

fn subject(app: &App) -> String {
    app.config
        .public_url
        .as_deref()
        .filter(|url| url.starts_with("https://"))
        .map(|url| url.trim_end_matches('/').to_string())
        .unwrap_or_else(|| "mailto:dozy@samlo.cloud".to_string())
}

/// Builds and encrypts one message for a subscription. Kept apart so tests can check the VAPID headers
/// without dialing Apple's or any other push service.
fn build(
    vapid: &Vapid,
    subscription: &PushSubscription,
    payload: &[u8],
    priority: u8,
    subject: &str,
) -> Result<WebPushMessage> {
    let info = SubscriptionInfo::new(&subscription.endpoint, &subscription.p256dh, &subscription.auth);
    let mut signature = VapidSignatureBuilder::from_base64(&vapid.private, &info)?;
    signature.add_claim("sub", subject);
    let mut builder = WebPushMessageBuilder::new(&info);
    builder.set_payload(ContentEncoding::Aes128Gcm, payload);
    builder.set_ttl(24 * 60 * 60);
    builder.set_urgency(if priority >= 4 { Urgency::High } else { Urgency::Normal });
    builder.set_vapid_signature(signature.build()?);
    Ok(builder.build()?)
}

pub async fn send(app: &App, title: &str, message: &str, priority: u8, path: &str) -> Result<Report> {
    let subscriptions = app.store.push_subscriptions()?;
    if subscriptions.is_empty() {
        return Ok(Report::default());
    }
    let payload = payload(title, message, &click_url(app, path), priority);
    let subject = subject(app);
    let mut report = Report::default();

    for subscription in subscriptions {
        let message = match build(&app.vapid, &subscription, &payload, priority, &subject) {
            Ok(message) => message,
            Err(e) => {
                report.failed += 1;
                eprintln!("push: message non chiffré : {e:#}");
                continue;
            }
        };
        let Some(body) = message.payload.as_ref() else {
            report.failed += 1;
            continue;
        };
        let mut request = app
            .http
            .post(message.endpoint.to_string())
            .timeout(Duration::from_secs(20))
            .header("TTL", message.ttl.to_string())
            .header("Content-Type", "application/octet-stream")
            .header("Content-Encoding", body.content_encoding.to_str())
            .header("Content-Length", body.content.len().to_string());
        if let Some(urgency) = message.urgency {
            request = request.header("Urgency", urgency.to_string());
        }
        if let Some(topic) = message.topic {
            request = request.header("Topic", topic);
        }
        for (key, value) in &body.crypto_headers {
            request = request.header(*key, value);
        }
        match request.body(body.content.clone()).send().await {
            Ok(response) if response.status().is_success() => report.sent += 1,
            Ok(response) if matches!(response.status().as_u16(), 404 | 410) => {
                // The browser dropped or rotated the subscription; stop trying it.
                app.store.delete_push_subscription(&subscription.endpoint)?;
                report.removed += 1;
            }
            Ok(response) => {
                report.failed += 1;
                eprintln!("push: service de push a répondu {}", response.status());
            }
            Err(e) => {
                report.failed += 1;
                eprintln!("push: envoi impossible : {e}");
            }
        }
    }
    Ok(report)
}

pub async fn send_test(app: &App) -> Result<Report> {
    send(
        app,
        "Dozy : notification de test",
        "Les notifications fonctionnent sur cet appareil.",
        3,
        "/settings",
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_subscription() -> PushSubscription {
        PushSubscription {
            endpoint: "https://updates.push.services.mozilla.com/wpush/v2/example".into(),
            p256dh: "BGa4N1PI79lboMR_YrwCiCsgp35DRvedt7opHcf0yM3iOBTSoQYqQLwWxAfRKE6tsDnReWmhsImkhDF_DBdkNSU".into(),
            auth: "EvcWjEgzr4rbvhfi3yds0A".into(),
        }
    }

    #[test]
    fn vapid_keys_are_created_once_and_the_public_key_is_uncompressed() {
        let path = std::env::temp_dir().join(format!("dozy-vapid-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let store = Store::open(&path).unwrap();
        let first = Vapid::load_or_create(&store).unwrap();
        let second = Vapid::load_or_create(&store).unwrap();
        assert_eq!(first.private, second.private);
        assert_eq!(first.public, second.public);
        let raw = URL_SAFE_NO_PAD.decode(&first.public).unwrap();
        assert_eq!(raw.len(), 65);
        assert_eq!(raw[0], 0x04);
        drop(store);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn a_push_message_carries_vapid_and_encrypted_aes128gcm_headers() {
        let private = URL_SAFE_NO_PAD.encode(SigningKey::generate().to_bytes());
        let vapid = Vapid::new(private).unwrap();
        let payload = payload("Dozy", "Un test", "https://dozy.samlo.cloud/", 4);
        let message = build(&vapid, &sample_subscription(), &payload, 4, "https://dozy.samlo.cloud").unwrap();
        let body = message.payload.unwrap();
        assert_eq!(body.content_encoding.to_str(), "aes128gcm");
        assert!(!body.content.is_empty());
        let authorization = body
            .crypto_headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
            .map(|(_, v)| v.as_str())
            .unwrap();
        assert!(authorization.starts_with("vapid t="), "got {}", &authorization[..authorization.len().min(20)]);
        assert!(String::from_utf8(payload.clone()).unwrap().contains("\"body\":\"Un test\""));
    }

    #[test]
    fn long_messages_are_trimmed_before_encryption() {
        for message in ["é".repeat(2500), "🚀".repeat(1200)] {
            let encoded = payload("Dozy", &message, "/", 3);
            let parsed: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
            let body = parsed["body"].as_str().unwrap();
            assert!(body.ends_with('…'));
            assert!(body.len() <= 3000, "body is {} bytes", body.len());
            assert!(encoded.len() < 3993, "payload is {} bytes", encoded.len());
        }
    }
}
