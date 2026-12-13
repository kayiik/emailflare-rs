use serde::Serialize;
use serde_json::{json, Value};

use crate::config::MailDriver;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::util::new_id;

#[derive(Debug, Clone, Serialize)]
pub struct OutboundAttachment {
    pub filename: String,
    /// Base64-encoded content.
    pub content: String,
    #[serde(rename = "type")]
    pub content_type: String,
    pub disposition: String,
}

#[derive(Debug, Clone)]
pub struct OutboundMessage {
    pub from_address: String,
    pub from_name: Option<String>,
    pub to: String,
    pub subject: String,
    pub html: Option<String>,
    pub text: Option<String>,
    pub reply_to: Option<String>,
    pub headers: Vec<(String, String)>,
    pub attachments: Vec<OutboundAttachment>,
}

pub struct Delivery {
    pub id: String,
}

/// Deliver one message through the configured driver.
///
/// `MailDriver::Log` simulates delivery without logging any part of the message.
pub async fn deliver(state: &AppState, msg: &OutboundMessage) -> AppResult<Delivery> {
    match state.cfg.mail_driver {
        MailDriver::Log => {
            tracing::info!("maildriver=log simulated delivery");
            Ok(Delivery {
                id: format!("local-{}", new_id()),
            })
        }
        MailDriver::Cloudflare => {
            let (Some(token), Some(account)) = (
                state.cfg.cf_api_token.as_deref(),
                state.cfg.cf_account_id.as_deref(),
            ) else {
                return Err(AppError::internal(
                    "mail_delivery",
                    "missing_credentials",
                    "Cloudflare credentials are not configured",
                ));
            };

            let from: Value = match &msg.from_name {
                Some(name) if !name.trim().is_empty() => {
                    json!({ "address": msg.from_address, "name": name })
                }
                _ => json!(msg.from_address),
            };

            let mut body = json!({
                "from": from,
                "to": msg.to,
                "subject": msg.subject,
            });
            if let Some(html) = &msg.html {
                body["html"] = json!(html);
            }
            if let Some(text) = &msg.text {
                body["text"] = json!(text);
            }
            if let Some(reply_to) = &msg.reply_to {
                body["reply_to"] = json!(reply_to);
            }
            if !msg.headers.is_empty() {
                body["headers"] = json!(msg
                    .headers
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<std::collections::BTreeMap<_, _>>());
            }
            if !msg.attachments.is_empty() {
                body["attachments"] = json!(msg.attachments);
            }

            let url = format!(
                "https://api.cloudflare.com/client/v4/accounts/{}/email/sending/send",
                account
            );
            let response = state
                .http
                .post(url)
                .bearer_auth(token)
                .json(&body)
                .send()
                .await?;

            let status = response.status();
            let decoded = response.json::<Value>().await;
            // Classify failures of the shared driver separately from individual
            // message rejections. Preserve existing responses and retry behavior.
            if status.is_server_error() {
                crate::error::report_internal("mail_delivery", "provider_unavailable");
            } else if status == reqwest::StatusCode::UNAUTHORIZED {
                crate::error::report_internal("mail_delivery", "provider_auth");
            } else if status.is_success() && decoded.is_err() {
                crate::error::report_internal("mail_delivery", "invalid_response");
            }
            let payload = decoded.unwrap_or_else(|_| json!({}));

            if !status.is_success()
                || payload.get("success").and_then(Value::as_bool) == Some(false)
            {
                let message = payload
                    .get("errors")
                    .and_then(Value::as_array)
                    .and_then(|errors| errors.first())
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("Cloudflare rejected the message")
                    .to_string();
                return Err(AppError::bad_request(message));
            }

            let id = payload
                .pointer("/result/id")
                .or_else(|| payload.pointer("/result/message_id"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("cf-{}", new_id()));

            Ok(Delivery { id })
        }
    }
}
