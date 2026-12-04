use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Domain {
    pub id: String,
    pub name: String,
    pub cf_zone_id: String,
    pub cf_subdomain_id: Option<String>,
    pub dkim_selector: Option<String>,
    pub return_path_domain: Option<String>,
    pub verified: i64,
    pub dns_status: String,
    pub routing_status: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Template {
    pub id: String,
    pub name: String,
    pub slug: Option<String>,
    pub subject: String,
    pub html_body: String,
    pub text_body: Option<String>,
    pub layout: Option<String>,
    pub is_system: i64,
    pub domain_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ApiKey {
    pub id: String,
    pub name: String,
    #[serde(skip)]
    #[allow(dead_code)]
    pub key_hash: String,
    pub key_prefix: String,
    pub scope: String,
    pub key_type: String,
    pub active: i64,
    pub last_used_at: Option<String>,
    pub send_count: i64,
    pub created_at: String,
    /// Set when the key acts as a user (agent tokens). `None` is a send-only key.
    pub user_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct EmailLog {
    pub id: String,
    pub to_address: String,
    pub from_address: String,
    pub subject: String,
    pub status: String,
    pub cf_message_id: Option<String>,
    pub domain_id: Option<String>,
    pub template_id: Option<String>,
    pub api_key_id: Option<String>,
    pub idempotency_key: Option<String>,
    pub error: Option<String>,
    pub is_test: i64,
    pub bounced_at: Option<String>,
    pub html_body: Option<String>,
    pub text_body: Option<String>,
    pub sent_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Suppression {
    pub id: String,
    pub email: String,
    pub reason: String,
    pub domain_id: Option<String>,
    pub email_log_id: Option<String>,
    pub list_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct EmailList {
    pub id: String,
    pub name: String,
    pub slug: Option<String>,
    pub description: Option<String>,
    pub domain_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct User {
    pub id: String,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password_hash: String,
    pub user_type: String,
    pub access_types: String,
    #[serde(skip)]
    pub totp_secret: Option<String>,
    #[serde(skip)]
    #[allow(dead_code)]
    pub totp_pending_secret: Option<String>,
    pub totp_enabled: i64,
    /// Provisioned accounts (agents) cannot sign in through the browser.
    pub login_disabled: i64,
    #[serde(default)]
    pub token_version: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct SessionUser {
    pub id: String,
    pub name: String,
    pub email: String,
    pub user_type: String,
    pub access_types: String,
    pub token_version: i64,
    pub login_disabled: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Inbox {
    pub id: String,
    pub email: String,
    pub display_name: String,
    pub mode: String,
    pub routing_configured: i64,
    pub routing_error: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Person {
    pub id: String,
    pub email: String,
    pub name: Option<String>,
    pub inbox_address: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct InboxEmail {
    pub id: String,
    pub person_id: String,
    pub thread_id: String,
    pub inbox_address: String,
    pub subject: String,
    pub body_html: Option<String>,
    pub body_text: Option<String>,
    pub body_r2_key: Option<String>,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub spf: Option<String>,
    pub dkim: Option<String>,
    pub dmarc: Option<String>,
    /// Upstream spam score (Cloudflare's `X-Cf-Spamh-Score` is 0-5).
    pub spam_score: Option<f64>,
    pub is_read: i64,
    pub received_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct SentEmail {
    pub id: String,
    pub person_id: Option<String>,
    pub thread_id: String,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub message_id: Option<String>,
    pub thread_token: Option<String>,
    pub from_address: String,
    pub to_address: String,
    pub subject: String,
    pub body_text: Option<String>,
    pub body_html: Option<String>,
    pub status: String,
    pub cf_message_id: Option<String>,
    pub sent_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Sequence {
    pub id: String,
    pub name: String,
    pub steps: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Webhook {
    pub id: String,
    pub url: String,
    pub secret: String,
    pub events: String,
    pub active: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[allow(dead_code)]
pub struct AuditEntry {
    pub id: String,
    pub actor_id: Option<String>,
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub detail: Option<String>,
    pub created_at: String,
}
