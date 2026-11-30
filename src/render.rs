use serde_json::{Map, Value};

use crate::util::{html_escape, percent_encode};

/// Replace `{{key}}` / `{{ key }}` placeholders with stringified variable values.
pub fn apply_variables(template: &str, vars: &Map<String, Value>) -> String {
    let mut out = template.to_string();
    for (key, value) in vars {
        let rendered = match value {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        let tight = format!("{{{{{}}}}}", key);
        let spaced = format!("{{{{ {} }}}}", key);
        out = out.replace(&tight, &rendered);
        out = out.replace(&spaced, &rendered);
    }
    out
}

/// Generic branded wrapper used when a template has a `layout` (upstream maps
/// each layout to a React Email component; this is the plain-HTML equivalent).
pub fn render_layout(layout: &str, vars: &Map<String, Value>, app_name: &str) -> String {
    let body = layout_body(layout, vars);
    let preheader = vars
        .get("preheader")
        .and_then(Value::as_str)
        .map(|s| {
            format!(
                "<div style=\"display:none;max-height:0;overflow:hidden\">{}</div>",
                html_escape(s)
            )
        })
        .unwrap_or_default();

    format!(
        r#"<!doctype html>
<html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"></head>
<body style="margin:0;padding:0;background:#f4f5f7;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;color:#111827">
{preheader}
<table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="background:#f4f5f7;padding:32px 12px"><tr><td align="center">
<table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="max-width:560px;background:#ffffff;border-radius:12px;overflow:hidden;border:1px solid #e5e7eb">
<tr><td style="background:#111827;padding:20px 28px;color:#ffffff;font-size:15px;font-weight:700">{app_name}</td></tr>
<tr><td style="padding:32px 28px;font-size:15px;line-height:1.65">{body}</td></tr>
<tr><td style="padding:18px 28px;background:#f9fafb;color:#6b7280;font-size:12px;border-top:1px solid #e5e7eb">Sent by {app_name}</td></tr>
</table>
</td></tr></table>
</body></html>"#,
        preheader = preheader,
        app_name = html_escape(app_name),
        body = body
    )
}

fn layout_body(layout: &str, vars: &Map<String, Value>) -> String {
    let app = |vars: &Map<String, Value>| {
        vars.get("appName")
            .and_then(Value::as_str)
            .unwrap_or("your app")
            .to_string()
    };
    let name = vars.get("name").and_then(Value::as_str).unwrap_or("there");
    let code = vars.get("code").and_then(Value::as_str).unwrap_or("");

    match layout {
        "welcome" => format!(
            "<h1 style=\"margin:0 0 16px;font-size:24px\">Welcome, {}</h1><p>Your {} account is ready.</p><p><a href=\"{}\" style=\"display:inline-block;background:#111827;color:#fff;padding:11px 18px;border-radius:8px;text-decoration:none\">Get started</a></p>",
            html_escape(name),
            html_escape(&app(vars)),
            html_escape(vars.get("actionUrl").and_then(Value::as_str).unwrap_or("#"))
        ),
        "otp" => format!(
            "<h1 style=\"margin:0 0 16px;font-size:22px\">Your verification code</h1><p style=\"font-size:30px;font-weight:700;letter-spacing:6px;margin:12px 0\">{}</p><p style=\"color:#6b7280;font-size:13px\">This code expires in 10 minutes.</p>",
            html_escape(code)
        ),
        "magic-link" | "password-reset" | "email-verify" => {
            let title = match layout {
                "magic-link" => "Your sign-in link",
                "password-reset" => "Reset your password",
                _ => "Verify your email",
            };
            format!(
                "<h1 style=\"margin:0 0 16px;font-size:22px\">{}</h1><p>Click the button below to continue.</p><p style=\"margin:20px 0\"><a href=\"{}\" style=\"display:inline-block;background:#111827;color:#fff;padding:11px 18px;border-radius:8px;text-decoration:none\">Continue</a></p>",
                title,
                html_escape(vars.get("actionUrl").and_then(Value::as_str).unwrap_or("#"))
            )
        }
        "alert" => format!(
            "<h1 style=\"margin:0 0 12px;font-size:22px\">{}</h1><p>{}</p>",
            html_escape(vars.get("title").and_then(Value::as_str).unwrap_or("Alert")),
            html_escape(vars.get("body").and_then(Value::as_str).unwrap_or(""))
        ),
        _ => format!(
            "<h1 style=\"margin:0 0 16px;font-size:22px\">{}</h1><p>{}</p>",
            html_escape(vars.get("title").and_then(Value::as_str).unwrap_or("Notification")),
            html_escape(vars.get("body").and_then(Value::as_str).unwrap_or(""))
        ),
    }
}

/// Rewrite outbound links through the click tracker and append an open pixel.
/// Returns the rewritten HTML and the original URLs that were instrumented, so
/// the caller can record which links it actually issued.
pub fn instrument_tracking(html: &str, origin: &str, token: &str) -> (String, Vec<String>) {
    let mut out = html.to_string();
    let click_prefix = format!("{}/v1/t/c/{}?url=", origin, token);
    let mut search_from = 0;
    let mut targets: Vec<String> = Vec::new();
    while let Some(pos) = out[search_from..].find("href=\"http") {
        let start = search_from + pos + "href=\"".len();
        search_from = start;
        let url: String = out[start..].chars().take_while(|c| *c != '"').collect();
        if url.contains("/v1/t/c/") {
            continue;
        }
        if !targets.iter().any(|t| t == &url) {
            targets.push(url.clone());
        }
        let encoded = percent_encode(&url);
        out.replace_range(
            start..start + url.len(),
            &format!("{}{}", click_prefix, encoded),
        );
    }

    let pixel = format!(
        "<img src=\"{}/v1/t/o/{}\" width=\"1\" height=\"1\" alt=\"\" style=\"display:block;border:0;outline:none;text-decoration:none\">",
        origin, token
    );
    let out = if out.contains("</body>") {
        out.replace("</body>", &format!("{}{}", pixel, "</body>"))
    } else {
        format!("{}{}", out, pixel)
    };
    (out, targets)
}
