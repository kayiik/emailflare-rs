use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use sqlx::SqlitePool;
use tokio::sync::broadcast;

use crate::config::Config;

pub struct AppState {
    pub db: SqlitePool,
    pub cfg: Config,
    pub http: reqwest::Client,
    /// key -> (window start, count). Used for per-API-key send rate limiting.
    pub rate: Mutex<HashMap<String, (Instant, u32)>>,
    /// In-process replacement for the Durable Object notification hub.
    pub notify: broadcast::Sender<String>,
}

pub type SharedState = std::sync::Arc<AppState>;

impl AppState {
    pub fn new(db: SqlitePool, cfg: Config) -> Self {
        let (notify, _) = broadcast::channel(256);
        Self {
            db,
            cfg,
            http: reqwest::Client::builder()
                .user_agent("emailflare-rs/0.1")
                .build()
                .expect("http client"),
            rate: Mutex::new(HashMap::new()),
            notify,
        }
    }

    /// Simple fixed-window limiter. Returns true when the request is allowed.
    pub fn allow(&self, key: &str, limit: u32, window_secs: u64) -> bool {
        let mut guard = self.rate.lock().unwrap();
        let now = Instant::now();
        let entry = guard.entry(key.to_string()).or_insert((now, 0));
        if now.duration_since(entry.0).as_secs() >= window_secs {
            *entry = (now, 0);
        }
        if entry.1 >= limit {
            return false;
        }
        entry.1 += 1;
        true
    }

    pub fn notify(&self, event: serde_json::Value) {
        let _ = self.notify.send(event.to_string());
    }
}
