//! Durable, per-account Standard Webhooks delivery. Never put mail content in the queue.
use std::{net::IpAddr, time::Duration};

use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::{stream, StreamExt};
use hmac::{Hmac, Mac};
use reqwest::{Client, Url};
use serde_json::json;
use sha2::Sha256;
use sqlx::{SqliteConnection, SqlitePool};

use crate::{
    error::{AppError, AppResult},
    state::SharedState,
};

pub async fn enqueue(
    db: &mut SqliteConnection,
    inbox: &str,
    email: &str,
    thread: &str,
    authenticated_sender: Option<&str>,
    now: &str,
) -> AppResult<()> {
    let body = json!({
        "type": "email.received",
        "timestamp": now,
        "data": { "inboxId": inbox, "emailId": email, "threadId": thread }
    })
    .to_string();
    sqlx::query(
        "INSERT INTO notification_deliveries (id,inbox_id,user_id,email_id,authenticated_sender,body)
         SELECT lower(hex(randomblob(16))), n.inbox_id,n.user_id,?,?,?
         FROM active_notification_accounts n WHERE n.inbox_id=? AND
         (n.mode='all' OR (n.mode='selected' AND EXISTS (
            SELECT 1 FROM notification_senders s WHERE s.inbox_id=n.inbox_id
            AND s.user_id=n.user_id AND s.sender=?)))"
    )
    .bind(email)
    .bind(authenticated_sender)
    .bind(body)
    .bind(inbox)
    .bind(authenticated_sender)
    .execute(db)
    .await?;
    Ok(())
}

pub fn endpoint(raw: &str) -> AppResult<Url> {
    let bad = || {
        AppError::bad_request(
            "Use a public HTTPS webhook with a DNS name and no credentials or fragment",
        )
    };
    let url = Url::parse(raw).map_err(|_| bad())?;
    let name = url.domain().ok_or_else(bad)?.trim_end_matches('.');
    if raw.len() > 2048
        || url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !name.contains('.')
        || name.ends_with(".localhost")
        || name.ends_with(".local")
    {
        return Err(bad());
    }
    Ok(url)
}

pub fn signing_key(secret: &str) -> AppResult<Vec<u8>> {
    secret
        .strip_prefix("whsec_")
        .filter(|s| s.len() <= 128)
        .and_then(|s| STANDARD.decode(s).ok())
        .filter(|k| k.len() >= 16)
        .ok_or_else(|| {
            AppError::bad_request(
                "Expected a whsec_ signing secret with at least 16 base64-encoded key bytes",
            )
        })
}

// A mailbox member supplies the destination. Resolve once, reject non-public
// answers, then pin those IPs for this request. Never follow a redirect.
fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 192 && ((b == 0 && c == 0) || (b == 88 && c == 99)))
                || (a == 198 && (b == 18 || b == 19)))
        }
        IpAddr::V6(v) => {
            let [a, b, ..] = v.segments();
            (0x2000..0x4000).contains(&a)
                && a != 0x2002
                && a != 0x3fff
                && !(a == 0x2001 && (b < 0x200 || b == 0xdb8))
        }
    }
}

#[derive(sqlx::FromRow)]
struct Delivery {
    id: String,
    body: String,
    url: String,
    secret: String,
    attempts: i64,
}

fn signature(key: &[u8], id: &str, timestamp: i64, body: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC key");
    mac.update(format!("{id}.{timestamp}.{body}").as_bytes());
    format!("v1,{}", STANDARD.encode(mac.finalize().into_bytes()))
}

async fn post(client: Client, url: Url, d: &Delivery) -> Option<u16> {
    let timestamp = chrono::Utc::now().timestamp();
    let key = signing_key(&d.secret).ok()?;
    let response = client
        .post(url)
        .header("content-type", "application/json")
        .header("webhook-id", &d.id)
        .header("webhook-timestamp", timestamp)
        .header(
            "webhook-signature",
            signature(&key, &d.id, timestamp, &d.body),
        )
        .body(d.body.clone())
        .send()
        .await
        .ok()?;
    Some(response.status().as_u16())
}

async fn send(d: &Delivery) -> Option<u16> {
    let url = endpoint(&d.url).ok()?;
    let host = url.domain()?;
    let addresses: Vec<_> = tokio::net::lookup_host((host, url.port_or_known_default()?))
        .await
        .ok()?
        .collect();
    if addresses.is_empty() || !addresses.iter().all(|addr| public_ip(addr.ip())) {
        return None;
    }
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs(host, &addresses)
        .build()
        .ok()?;
    post(client, url, d).await
}

fn outcome(code: Option<u16>, attempts: i64) -> (&'static str, i64) {
    match code {
        Some(200..=299) => ("delivered", 0),
        None | Some(408 | 429 | 500..=599) if attempts < 16 => {
            ("pending", (5_i64 << (attempts - 1)).min(3600))
        }
        _ => ("failed", 0),
    }
}

async fn deliver(db: &SqlitePool, id: &str, trusted: bool) -> AppResult<()> {
    // Claim with a lease. An interrupted process leaves a recoverable pending row.
    let claim = sqlx::query(
        "UPDATE notification_deliveries SET next_attempt=unixepoch()+60, attempts=attempts+1
        WHERE id=? AND status='pending' AND next_attempt<=unixepoch()",
    )
    .bind(id)
    .execute(db)
    .await?;
    if claim.rows_affected() == 0 {
        return Ok(());
    }
    let row = sqlx::query_as::<_, Delivery>(
        "SELECT d.id,d.body,d.attempts,n.url,n.secret FROM notification_deliveries d
         JOIN active_notification_accounts n USING(inbox_id,user_id)
         WHERE d.id=? AND d.status='pending' AND (d.email_id IS NULL OR n.mode='all' OR
          (n.mode='selected' AND ? AND EXISTS (SELECT 1 FROM notification_senders s
           WHERE s.inbox_id=d.inbox_id AND s.user_id=d.user_id AND s.sender=d.authenticated_sender)))"
    )
    .bind(id)
    .bind(trusted)
    .fetch_optional(db)
    .await?;
    let (status, delay, code) = if let Some(d) = row {
        let code = tokio::time::timeout(Duration::from_secs(10), send(&d))
            .await
            .ok()
            .flatten();
        let (status, delay) = outcome(code, d.attempts);
        (status, delay, code)
    } else {
        ("cancelled", 0, None)
    };
    sqlx::query(
        "UPDATE notification_deliveries SET status=?,next_attempt=unixepoch()+?,last_status=?
                 WHERE id=? AND status='pending'",
    )
    .bind(status)
    .bind(delay)
    .bind(code.map(i64::from))
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

async fn process_due(db: &SqlitePool, trusted: bool) -> AppResult<()> {
    let ids = sqlx::query_scalar::<_, String>(
        "SELECT id FROM notification_deliveries
         WHERE status='pending' AND next_attempt<=unixepoch()
         ORDER BY next_attempt,created_at LIMIT 16",
    )
    .fetch_all(db)
    .await?;
    stream::iter(ids)
        .for_each_concurrent(4, |id| async move {
            if let Err(err) = deliver(db, &id, trusted).await {
                tracing::warn!(%err, %id, "notification attempt failed");
            }
        })
        .await;
    Ok(())
}

pub async fn run(state: SharedState) {
    let db = &state.db;
    let mut prune = tokio::time::interval(Duration::from_secs(3600));
    loop {
        tokio::select! {
            _ = prune.tick() => {
                let expired = sqlx::query(
                    "DELETE FROM notification_deliveries
                     WHERE status!='pending' AND created_at<unixepoch()-604800"
                );
                if let Err(err) = expired.execute(db).await {
                    tracing::warn!(%err, "could not prune notification history");
                }
            }
            _ = tokio::time::sleep(Duration::from_secs(1)) => {
                if let Err(err) = process_due(db, state.cfg.authenticated_inbound()).await {
                    tracing::warn!(%err, "notification queue unavailable");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        http::{HeaderMap, StatusCode},
        routing, Router,
    };

    #[test]
    fn blocks_non_public_destinations() {
        for ip in [
            "127.0.0.1",
            "10.2.3.4",
            "100.64.0.1",
            "0.0.0.0",
            "192.168.0.1",
            "169.254.169.254",
            "::1",
            "::ffff:127.0.0.1",
            "fc00::1",
            "fe80::1",
            "2001:db8::1",
            "64:ff9b::1",
        ] {
            assert!(!public_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "2606:4700:4700::1111"] {
            assert!(public_ip(ip.parse().unwrap()));
        }
        for url in [
            "https://localhost/",
            "https://user:pwd@hooks.example.org/",
            "https://[::1]/",
            "https://2130706433/",
            "https://hooks.example.org/#route",
            "http://hooks.example.org/",
        ] {
            assert!(endpoint(url).is_err());
        }
    }

    #[test]
    fn acknowledgements_and_retry_budget() {
        for code in [200, 202, 204] {
            assert_eq!(outcome(Some(code), 1), ("delivered", 0));
        }
        for code in [None, Some(429), Some(503), Some(408)] {
            assert_eq!(outcome(code, 1), ("pending", 5));
            assert_eq!(outcome(code, 2), ("pending", 10));
            assert_eq!(outcome(code, 15), ("pending", 3600));
            assert_eq!(outcome(code, 16), ("failed", 0));
        }
        for code in [301, 400, 401, 403, 404, 413] {
            assert_eq!(outcome(Some(code), 1), ("failed", 0));
        }
    }

    #[tokio::test]
    async fn signed_request_matches_standard_webhooks_at_receiver() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new().route(
            "/receive",
            routing::post(|headers: HeaderMap, body: String| async move {
                assert_eq!(headers["webhook-id"], "event-55");
                assert_eq!(headers["content-type"], "application/json");
                let stamp = headers["webhook-timestamp"].to_str().unwrap();
                let encoded = headers["webhook-signature"]
                    .to_str()
                    .unwrap()
                    .strip_prefix("v1,")
                    .unwrap();
                let mut mac = Hmac::<Sha256>::new_from_slice(&[42u8; 32]).unwrap();
                mac.update(format!("event-55.{stamp}.{body}").as_bytes());
                mac.verify_slice(&STANDARD.decode(encoded).unwrap())
                    .unwrap();
                assert_eq!(
                    body,
                    r#"{"type":"email.received","data":{"emailId":"abc"}}"#
                );
                StatusCode::ACCEPTED
            }),
        );
        let listener_task =
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let d = Delivery {
            id: "event-55".into(),
            body: r#"{"type":"email.received","data":{"emailId":"abc"}}"#.into(),
            url: format!("http://{address}/receive"),
            secret: format!("whsec_{}", STANDARD.encode([42u8; 32])),
            attempts: 1,
        };
        // Inject the local destination only into this transport-level test.
        let client = Client::builder().no_proxy().build().unwrap();
        assert_eq!(
            post(client, Url::parse(&d.url).unwrap(), &d).await,
            Some(202)
        );
        listener_task.abort();
    }
}
