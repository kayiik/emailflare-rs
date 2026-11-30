use std::str::FromStr;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;

use crate::config::Config;
use crate::util::now_iso;

pub async fn init(cfg: &Config) -> anyhow::Result<SqlitePool> {
    std::fs::create_dir_all(&cfg.data_dir)?;
    std::fs::create_dir_all(format!("{}/attachments", cfg.data_dir))?;

    let options = SqliteConnectOptions::from_str(&cfg.database_url)?
        .create_if_missing(true)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        .busy_timeout(std::time::Duration::from_secs(5))
        .foreign_keys(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(options)
        .await?;

    sqlx::migrate!("./migrations").run(&pool).await?;
    seed_system_templates(&pool).await?;
    Ok(pool)
}

/// A small but real subset of upstream's 50 system templates. The original
/// stores an empty `html_body` and renders a React Email layout per template;
/// here each row carries a self-contained HTML body and the `layout` is used as
/// a wrapper when a send references the template.
async fn seed_system_templates(pool: &SqlitePool) -> anyhow::Result<()> {
    let rows: &[(&str, &str, &str, &str, &str, &str)] = &[
        (
            "sys_welcome",
            "Welcome",
            "welcome",
            "Welcome to {{appName}}, {{name}}!",
            "<p>Hi {{name}},</p><p>Your account is ready. <a href=\"{{actionUrl}}\">Get started</a>.</p>",
            "welcome",
        ),
        (
            "sys_otp",
            "OTP Code",
            "otp",
            "Your {{appName}} verification code: {{code}}",
            "<p>Your verification code is:</p><p style=\"font-size:28px;font-weight:700;letter-spacing:4px\">{{code}}</p><p>This code expires in 10 minutes.</p>",
            "otp",
        ),
        (
            "sys_magic-link",
            "Magic Link",
            "magic-link",
            "Your sign-in link for {{appName}}",
            "<p>Sign in with the link below.</p><p><a href=\"{{actionUrl}}\">Sign in to {{appName}}</a></p>",
            "magic-link",
        ),
        (
            "sys_password-reset",
            "Password Reset",
            "password-reset",
            "Reset your {{appName}} password",
            "<p>We received a request to reset your password.</p><p><a href=\"{{actionUrl}}\">Choose a new password</a></p><p>This link expires in 15 minutes.</p>",
            "password-reset",
        ),
        (
            "sys_email-verify",
            "Email Verification",
            "email-verify",
            "Verify your email address for {{appName}}",
            "<p>Confirm your email address.</p><p><a href=\"{{actionUrl}}\">Verify email</a></p>",
            "email-verify",
        ),
        (
            "sys_notification",
            "Notification",
            "notification",
            "{{title}}",
            "<p>{{body}}</p>",
            "notification",
        ),
        (
            "sys_order-confirm",
            "Order Confirmation",
            "order-confirm",
            "Order #{{orderId}} confirmed",
            "<p>Thanks {{name}}, order <strong>#{{orderId}}</strong> is confirmed.</p><p>Total: {{total}}</p>",
            "order-confirm",
        ),
        (
            "sys_invoice",
            "Invoice",
            "invoice",
            "Invoice #{{invoiceId}} from {{appName}}",
            "<p>Invoice <strong>#{{invoiceId}}</strong> for {{amount}} is attached.</p>",
            "invoice",
        ),
        (
            "sys_team-invite",
            "Team Invitation",
            "team-invite",
            "{{inviterName}} invited you to join {{teamName}}",
            "<p>{{inviterName}} invited you to {{teamName}}.</p><p><a href=\"{{actionUrl}}\">Accept invitation</a></p>",
            "team-invite",
        ),
        (
            "sys_alert",
            "Alert",
            "alert",
            "[{{severity}}] {{title}}",
            "<p><strong>{{severity}}</strong>: {{body}}</p>",
            "alert",
        ),
        (
            "sys_digest",
            "Digest",
            "digest",
            "Your {{period}} digest — {{appName}}",
            "<p>Here is your {{period}} digest.</p><p>{{body}}</p>",
            "digest",
        ),
        (
            "sys_plain",
            "Plain Message",
            "plain",
            "{{subject}}",
            "<p>{{body}}</p>",
            "plain",
        ),
    ];

    let now = now_iso();
    for (id, name, slug, subject, body, layout) in rows {
        sqlx::query(
            "INSERT OR IGNORE INTO templates (id, name, slug, subject, html_body, text_body, layout, is_system, domain_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?, NULL, ?, 1, NULL, ?, ?)",
        )
        .bind(id)
        .bind(name)
        .bind(slug)
        .bind(subject)
        .bind(body)
        .bind(layout)
        .bind(&now)
        .bind(&now)
        .execute(pool)
        .await?;
    }
    Ok(())
}
