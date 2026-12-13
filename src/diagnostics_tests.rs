//! No external delivery, environment credentials or persistent test data.
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use axum::body::{to_bytes, Body};
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::config::{Config, MailDriver};
use crate::error::AppError;
use crate::state::{AppState, SharedState};

#[derive(Clone, Default)]
pub(crate) struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Capture {
    pub(crate) fn start() -> (Self, tracing::subscriber::DefaultGuard) {
        let captured = Self::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_env_filter("emailflare=debug,tower_http=debug")
            .with_writer(move || writer.clone())
            .finish();
        (captured, tracing::subscriber::set_default(subscriber))
    }

    pub(crate) fn read(&self) -> String {
        let text = String::from_utf8(self.0.lock().unwrap().clone()).unwrap();
        assert!(!text.contains("sentinel"));
        assert!(!text.contains("token="));
        assert!(!text.contains('@'));
        text
    }
}

pub(crate) async fn test_state(mail_driver: MailDriver) -> SharedState {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let cfg = Config {
        bind: "127.0.0.1:0".into(),
        database_url: "sqlite::memory:".into(),
        data_dir: String::new(),
        session_secret: "sentinel".into(),
        public_url: "https://sentinel.invalid".into(),
        cf_api_token: None,
        cf_account_id: None,
        mail_driver,
        cf_daily_limit: 0,
        inbound_secret: None,
        trust_inbound_auth_results: false,
        auto_verify_domains: false,
        setup_token: None,
        trust_proxy: false,
        api_key_rpm: 0,
    };
    Arc::new(AppState::new(db, cfg))
}

async fn forgot(state: &SharedState, email: &str) -> Value {
    let request = Request::post("/api/auth/forgot-password?token=sentinel")
        .header("content-type", "application/json")
        .extension(ConnectInfo(
            "127.0.0.1:1234".parse::<std::net::SocketAddr>().unwrap(),
        ))
        .body(Body::from(json!({"email": email}).to_string()))
        .unwrap();
    let response = crate::routes::router(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 2048).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn reset_is_private_with_no_sender_simulated_delivery_and_failed_delivery() {
    for driver in [MailDriver::Log, MailDriver::Cloudflare] {
        let state = test_state(driver.clone()).await;
        sqlx::query(
            "INSERT INTO users (id, name, email, password_hash, created_at)
            VALUES ('u', 'test', 'sentinel@example.invalid', 'unused', '0')",
        )
        .execute(&state.db)
        .await
        .unwrap();
        let (log, _guard) = Capture::start();
        let expected = forgot(&state, "unknown@example.invalid").await;
        assert_eq!(expected["ok"], true);
        assert!(!expected.to_string().contains("sentinel"));
        assert_eq!(forgot(&state, "sentinel@example.invalid").await, expected);
        assert!(!log.read().contains("ERROR"));
        sqlx::query(
            "INSERT INTO domains (id, name, cf_zone_id, verified, created_at)
            VALUES ('d', 'sentinel.invalid', 'unused', 1, '0')",
        )
        .execute(&state.db)
        .await
        .unwrap();
        assert_eq!(forgot(&state, "sentinel@example.invalid").await, expected);
        let text = log.read();
        assert!(!text.contains("Reset your EmailFlare password"));
        assert!(!text.contains("reset-password?"));
        if driver == MailDriver::Cloudflare {
            assert_eq!(text.matches("ERROR").count(), 1);
            assert!(text.contains("operation=mail_delivery class=missing_credentials"));
        } else {
            assert!(!text.contains("ERROR"));
            assert!(text.contains("simulated delivery"));
        }
    }
}

#[tokio::test]
async fn invalid_stored_values_report_once_and_keep_existing_step_behavior() {
    let state = test_state(MailDriver::Log).await;
    sqlx::raw_sql(
        "INSERT INTO sequences (id, name, steps, created_at, updated_at) VALUES
            ('a', 'a', '[]', '0', '0'), ('b', 'b', 'sentinel', '0', '0'),
            ('c', 'c', '[{}]', '0', '0');
         INSERT INTO sequence_enrollments
            (id, sequence_id, person_id, from_address, variables, enrolled_at, next_at) VALUES
            ('1', 'a', 'p', 'sentinel', '{}', '0', '0'),
            ('2', 'b', 'p', 'sentinel', '{}', '0', '0'),
            ('3', 'c', 'p', 'sentinel', 'sentinel', '0', '0'),
            ('4', 'missing', 'p', 'sentinel', '{}', '0', '0');",
    )
    .execute(&state.db)
    .await
    .unwrap();
    let (log, _guard) = Capture::start();
    crate::run_due_sequence_steps(&state).await.unwrap();
    crate::run_due_sequence_steps(&state).await.unwrap();
    let text = log.read();
    assert_eq!(text.matches("ERROR").count(), 2);
    for op in ["sequence_steps", "sequence_variables"] {
        assert_eq!(
            text.matches(&format!("operation={op} class=invalid_stored_json"))
                .count(),
            1
        );
    }
    let completed: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM sequence_enrollments WHERE status='completed'")
            .fetch_one(&state.db)
            .await
            .unwrap();
    assert_eq!(completed, 4);
}

#[test]
fn client_input_is_quiet_and_internal_errors_do_not_format_private_values() {
    let (log, _guard) = Capture::start();
    let invalid = serde_json::from_str::<Value>("sentinel").unwrap_err();
    assert_eq!(AppError::from(invalid).status, StatusCode::BAD_REQUEST);
    assert_eq!(
        AppError::from(sqlx::Error::RowNotFound).status,
        StatusCode::NOT_FOUND
    );
    assert!(log.read().is_empty());
    let db = AppError::from(sqlx::Error::Protocol("sentinel".into()));
    let storage = AppError::from(io::Error::other("sentinel"));
    let err = reqwest::Client::new()
        .get("https://[sentinel")
        .build()
        .unwrap_err();
    let request = AppError::from(err);
    for failure in [db, storage, request] {
        assert_eq!(failure.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(!failure.message.contains("sentinel"));
    }
    let text = log.read();
    assert_eq!(text.matches("ERROR").count(), 3);
    assert!(text.contains("operation=database class=sqlx"));
    assert!(text.contains("operation=storage class=io"));
    assert!(text.contains("operation=http_client class=invalid_request"));
}
