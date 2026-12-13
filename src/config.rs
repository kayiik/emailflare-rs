use std::env;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MailDriver {
    /// Do not contact any external service. Sends are recorded and logged.
    Log,
    /// Deliver through Cloudflare Email Sending.
    Cloudflare,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub bind: String,
    pub database_url: String,
    pub data_dir: String,
    pub session_secret: String,
    pub public_url: String,
    pub cf_api_token: Option<String>,
    pub cf_account_id: Option<String>,
    pub mail_driver: MailDriver,
    pub cf_daily_limit: i64,
    pub inbound_secret: Option<String>,
    /// The operator guarantees the first result comes from the receiving MX.
    pub(crate) trust_inbound_auth_results: bool,
    pub auto_verify_domains: bool,
    /// When set, `POST /api/setup` requires this exact token.
    pub setup_token: Option<String>,
    /// Trust `cf-connecting-ip` / `x-forwarded-for` for the client address.
    pub trust_proxy: bool,
    /// Requests per minute allowed per user-bound API key. 0 disables the
    /// budget. A runaway agent loop is the case this exists for.
    pub api_key_rpm: u32,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let _ = dotenvy::dotenv();

        let mail_driver = match env::var("MAIL_DRIVER")
            .unwrap_or_else(|_| "auto".into())
            .as_str()
        {
            "log" => MailDriver::Log,
            "cloudflare" => MailDriver::Cloudflare,
            _ => {
                if env::var("CF_API_TOKEN")
                    .map(|v| !v.is_empty())
                    .unwrap_or(false)
                    && env::var("CF_ACCOUNT_ID")
                        .map(|v| !v.is_empty())
                        .unwrap_or(false)
                {
                    MailDriver::Cloudflare
                } else {
                    MailDriver::Log
                }
            }
        };

        let session_secret = env::var("SESSION_SECRET").unwrap_or_else(|_| {
            let generated = crate::util::random_hex(32);
            tracing::warn!(
                "SESSION_SECRET not set; using an ephemeral secret. Sessions will not survive a restart."
            );
            generated
        });

        let database_url = env::var("DATABASE_URL")
            .unwrap_or_else(|_| "sqlite://data/emailflare.db?mode=rwc".into());
        let data_dir = env::var("DATA_DIR").unwrap_or_else(|_| "data".into());
        let public_url = env::var("PUBLIC_URL").unwrap_or_else(|_| "http://localhost:8788".into());

        Ok(Self {
            bind: env::var("BIND").unwrap_or_else(|_| "127.0.0.1:8788".into()),
            database_url,
            data_dir,
            session_secret,
            public_url: public_url.trim_end_matches('/').to_string(),
            cf_api_token: env::var("CF_API_TOKEN").ok().filter(|v| !v.is_empty()),
            cf_account_id: env::var("CF_ACCOUNT_ID").ok().filter(|v| !v.is_empty()),
            mail_driver,
            cf_daily_limit: env::var("CF_DAILY_LIMIT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(1000),
            inbound_secret: env::var("INBOUND_SECRET").ok().filter(|v| !v.is_empty()),
            trust_inbound_auth_results: env::var("TRUST_INBOUND_AUTH_RESULTS")
                .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")),
            auto_verify_domains: env::var("AUTO_VERIFY_DOMAINS")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false),
            setup_token: env::var("SETUP_TOKEN").ok().filter(|v| !v.is_empty()),
            trust_proxy: env::var("TRUST_PROXY")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false),
            api_key_rpm: env::var("API_KEY_RPM")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(600),
        })
    }

    pub fn authenticated_inbound(&self) -> bool {
        self.inbound_secret.is_some() && self.trust_inbound_auth_results
    }

    pub fn cloudflare_ready(&self) -> bool {
        self.cf_api_token.is_some() && self.cf_account_id.is_some()
    }
}
