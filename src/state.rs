use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use sqlx::SqlitePool;
use tokio::sync::broadcast;

use crate::config::Config;

/// Fixed-window request counter, keyed by whatever string the caller chooses
/// (`send:<key id>`, `api:<key id>`, …). One window per key: the window starts
/// at the key's first counted request and is replaced wholesale when it ages
/// out, so there is no per-request bookkeeping and no sweep task.
///
/// A `limit` of 0 means "off" and always allows. The map holds one entry per
/// active key, so it stays small; entries for retired keys are harmless.
pub struct RateLimiter {
    windows: Mutex<HashMap<String, (Instant, u32)>>,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl RateLimiter {
    pub fn new() -> Self {
        Self {
            windows: Mutex::new(HashMap::new()),
        }
    }

    /// Counts one request. Returns `false` when this call is over the limit.
    pub fn check(&self, key: &str, limit: u32, window_secs: u64) -> bool {
        if limit == 0 {
            return true;
        }
        let mut guard = self.windows.lock().unwrap();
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
}

pub struct AppState {
    pub db: SqlitePool,
    pub cfg: Config,
    pub http: reqwest::Client,
    /// Per-key counters: send quota and the API request budget.
    pub rate: RateLimiter,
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
            rate: RateLimiter::new(),
            notify,
        }
    }

    /// Simple fixed-window limiter. Returns true when the request is allowed.
    pub fn allow(&self, key: &str, limit: u32, window_secs: u64) -> bool {
        self.rate.check(key, limit, window_secs)
    }

    pub fn notify(&self, event: serde_json::Value) {
        let _ = self.notify.send(event.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_up_to_the_limit_then_denies() {
        let limiter = RateLimiter::new();
        for _ in 0..5 {
            assert!(limiter.check("api:k1", 5, 60));
        }
        assert!(!limiter.check("api:k1", 5, 60));
        assert!(!limiter.check("api:k1", 5, 60));
    }

    #[test]
    fn keys_do_not_share_a_budget() {
        let limiter = RateLimiter::new();
        assert!(limiter.check("api:k1", 1, 60));
        assert!(!limiter.check("api:k1", 1, 60));
        assert!(limiter.check("api:k2", 1, 60));
        assert!(limiter.check("send:k1", 1, 60));
    }

    #[test]
    fn zero_limit_is_off() {
        let limiter = RateLimiter::new();
        for _ in 0..100 {
            assert!(limiter.check("api:k1", 0, 60));
        }
    }

    #[test]
    fn window_rolls_over() {
        let limiter = RateLimiter::new();
        assert!(limiter.check("api:k1", 1, 1));
        assert!(!limiter.check("api:k1", 1, 1));
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert!(limiter.check("api:k1", 1, 1));
    }
}
