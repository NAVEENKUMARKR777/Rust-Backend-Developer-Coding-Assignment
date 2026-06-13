//! Integration tests for the Task Management API.
//!
//! These tests require running PostgreSQL and Redis instances.
//! Set TEST_DATABASE_URL and TEST_REDIS_URL environment variables,
//! or rely on defaults matching docker-compose.yml.
//!
//! Run with: cargo test -- --test-threads=1

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use serde_json::{json, Value};
use tower::ServiceExt; // for .oneshot()

use task_manager_api::{AppState, config::Config, cache, db, routes};

// ─── Helpers ──────────────────────────────────────────────────────────────────

async fn test_state() -> AppState {
    dotenvy::dotenv().ok();

    let database_url = std::env::var("TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@localhost:5432/taskdb_test".into());
    let redis_url = std::env::var("TEST_REDIS_URL")
        .unwrap_or_else(|_| "redis://127.0.0.1:6379".into());

    let config = Config {
        database_url: database_url.clone(),
        redis_url: redis_url.clone(),
        jwt_secret: "test-secret-key-for-integration-tests".into(),
        jwt_expiry_hours: 1,
        otp_expiry_minutes: 5,
        server_host: "127.0.0.1".into(),
        server_port: 8081,
    };

    let pg_pool = db::create_pool(&database_url).await.expect("DB pool failed");
    db::run_migrations(&pg_pool).await.expect("Migrations failed");

    let redis_pool = cache::create_pool(&redis_url).expect("Redis pool failed");

    AppState { db: pg_pool, cache: redis_pool, config }
}

fn build_router(state: AppState) -> axum::Router {
    routes::create_router(state)
}

fn post(uri: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("Content-Type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap()
}

fn post_auth(uri: &str, body: Value, token: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("Content-Type", "application/json")
        .header("Authorization", format!("Bearer {token}"))
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap()
}

fn get_auth(uri: &str, token: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(uri)
        .header("Authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

fn get(uri: &str) -> Request<Body> {
    Request::builder().method("GET").uri(uri).body(Body::empty()).unwrap()
}

async fn json_body(resp: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap_or(json!({}))
}

fn extract_otp(email_body: &str) -> String {
    email_body
        .split_whitespace()
        .find(|w| w.len() == 6 && w.chars().all(|c| c.is_ascii_digit()))
        .expect("OTP not found in email body")
        .to_string()
}

async fn get_token(app: &axum::Router, email: &str, password: &str) -> String {
    // Login
    let login_resp = app.clone()
        .oneshot(post("/auth/login", json!({ "email": email, "password": password })))
        .await.unwrap();
    assert_eq!(login_resp.status(), StatusCode::OK, "Login failed for {email}");
    let login_body = json_body(login_resp).await;
    let challenge_id = login_body["challenge_id"].as_str().unwrap();

    // Get OTP
    let log_resp = app.clone().oneshot(get("/dev/email-logs/latest")).await.unwrap();
    let log_body = json_body(log_resp).await;
    let otp = extract_otp(log_body["body"].as_str().unwrap_or(""));

    // Verify
    let verify_resp = app.clone()
        .oneshot(post("/auth/verify-2fa", json!({ "challenge_id": challenge_id, "code": otp })))
        .await.unwrap();
    assert_eq!(verify_resp.status(), StatusCode::OK, "2FA verify failed for {email}");
    let verify_body = json_body(verify_resp).await;
    verify_body["access_token"].as_str().expect("No access_token").to_string()
}

// ─── Tests ────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn test_health_check() {
    let state = test_state().await;
    let app = build_router(state);

    let resp = app.oneshot(get("/health")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["status"], "ok");
}

#[tokio::test]
async fn test_seed_users_idempotent() {
    let state = test_state().await;
    let app = build_router(state);

    // First call
    let r1 = app.clone().oneshot(post("/seed/users", json!({}))).await.unwrap();
    assert_eq!(r1.status(), StatusCode::CREATED);

    // Second call — idempotent
    let r2 = app.oneshot(post("/seed/users", json!({}))).await.unwrap();
    let body = json_body(r2).await;
    assert_eq!(body["skipped"].as_array().unwrap().len(), 2, "Both users should be skipped");
}

#[tokio::test]
async fn test_login_does_not_return_jwt() {
    let state = test_state().await;
    let app = build_router(state);

    app.clone().oneshot(post("/seed/users", json!({}))).await.unwrap();

    let resp = app
        .oneshot(post("/auth/login", json!({ "email": "admin@example.com", "password": "admin123" })))
        .await.unwrap();

    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;

    // Must NOT have a token yet
    assert!(body.get("access_token").is_none(), "JWT must not be returned at login step");
    // Must have a challenge
    assert!(body["challenge_id"].as_str().is_some(), "challenge_id must be present");
}

#[tokio::test]
async fn test_reused_otp_rejected() {
    let state = test_state().await;
    let app = build_router(state);

    app.clone().oneshot(post("/seed/users", json!({}))).await.unwrap();

    let login_resp = app.clone()
        .oneshot(post("/auth/login", json!({ "email": "admin@example.com", "password": "admin123" })))
        .await.unwrap();
    let login_body = json_body(login_resp).await;
    let challenge_id = login_body["challenge_id"].as_str().unwrap();

    let log_body = json_body(app.clone().oneshot(get("/dev/email-logs/latest")).await.unwrap()).await;
    let otp = extract_otp(log_body["body"].as_str().unwrap_or(""));

    // First use — success
    let r1 = app.clone()
        .oneshot(post("/auth/verify-2fa", json!({ "challenge_id": challenge_id, "code": &otp })))
        .await.unwrap();
    assert_eq!(r1.status(), StatusCode::OK);

    // Second use — must fail
    let r2 = app
        .oneshot(post("/auth/verify-2fa", json!({ "challenge_id": challenge_id, "code": &otp })))
        .await.unwrap();
    assert_eq!(r2.status(), StatusCode::UNAUTHORIZED, "Reused OTP must be rejected");
}

#[tokio::test]
async fn test_wrong_otp_rejected() {
    let state = test_state().await;
    let app = build_router(state);

    app.clone().oneshot(post("/seed/users", json!({}))).await.unwrap();

    let login_resp = app.clone()
        .oneshot(post("/auth/login", json!({ "email": "admin@example.com", "password": "admin123" })))
        .await.unwrap();
    let login_body = json_body(login_resp).await;
    let challenge_id = login_body["challenge_id"].as_str().unwrap();

    let r = app
        .oneshot(post("/auth/verify-2fa", json!({ "challenge_id": challenge_id, "code": "000000" })))
        .await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "Wrong OTP must be rejected");
}

#[tokio::test]
async fn test_staff_cannot_create_task() {
    let state = test_state().await;
    let app = build_router(state);

    app.clone().oneshot(post("/seed/users", json!({}))).await.unwrap();
    let bond_token = get_token(&app, "jamesbond@example.com", "bond007").await;

    let resp = app
        .oneshot(post_auth("/tasks", json!({ "title": "Bond Task", "priority": "low" }), &bond_token))
        .await.unwrap();

    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "Staff must not create tasks");
}

#[tokio::test]
async fn test_full_validation_workflow() {
    let state = test_state().await;
    let app = build_router(state.clone());

    // 1. Seed
    app.clone().oneshot(post("/seed/users", json!({}))).await.unwrap();

    // 2. Get admin token
    let admin_token = get_token(&app, "admin@example.com", "admin123").await;
    assert!(!admin_token.is_empty(), "Admin JWT must be non-empty");

    // 3. Create exactly 5 tasks
    let priorities = ["high", "medium", "low", "medium", "high"];
    let mut task_ids: Vec<String> = Vec::new();

    for (i, prio) in priorities.iter().enumerate() {
        let resp = app.clone()
            .oneshot(post_auth("/tasks",
                json!({ "title": format!("Task {}", i + 1), "priority": prio }),
                &admin_token))
            .await.unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED, "Task creation failed");
        let body = json_body(resp).await;
        task_ids.push(body["task_id"].as_str().unwrap().to_string());
    }
    assert_eq!(task_ids.len(), 5, "Exactly 5 tasks must be created");

    // 4. Get James Bond's user_id from DB
    let bond_id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
        .bind("jamesbond@example.com")
        .fetch_one(&state.db)
        .await
        .expect("James Bond user not found");

    // 5. Assign exactly 3 tasks to James Bond
    let assign_ids: Vec<uuid::Uuid> = task_ids[0..3]
        .iter()
        .map(|id| uuid::Uuid::parse_str(id).unwrap())
        .collect();

    let assign_resp = app.clone()
        .oneshot(post_auth("/tasks/assign",
            json!({ "task_ids": assign_ids, "user_id": bond_id }),
            &admin_token))
        .await.unwrap();
    assert_eq!(assign_resp.status(), StatusCode::OK);
    let assign_body = json_body(assign_resp).await;
    assert_eq!(assign_body["assigned_count"], 3, "Exactly 3 tasks must be assigned");

    // 6. Login as James Bond
    let bond_token = get_token(&app, "jamesbond@example.com", "bond007").await;
    assert!(!bond_token.is_empty(), "Bond JWT must be non-empty");

    // 7. James Bond cannot create a task → 403
    let forbid_resp = app.clone()
        .oneshot(post_auth("/tasks", json!({ "title": "Bond's Task", "priority": "low" }), &bond_token))
        .await.unwrap();
    assert_eq!(forbid_resp.status(), StatusCode::FORBIDDEN, "Staff must get 403");

    // 8. James Bond views tasks — cache MISS
    let view1 = app.clone()
        .oneshot(get_auth("/tasks/view-my-tasks", &bond_token))
        .await.unwrap();
    assert_eq!(view1.status(), StatusCode::OK);
    let view1_body = json_body(view1).await;

    assert_eq!(view1_body["cache"]["hit"], false, "First call must be cache miss");
    assert_eq!(view1_body["summary"]["total_assigned_tasks"], 3, "Must see exactly 3 tasks");
    assert_eq!(view1_body["user"]["email"], "jamesbond@example.com");
    assert_eq!(view1_body["user"]["role"], "staff");

    // 9. James Bond views tasks again — cache HIT
    let view2 = app.clone()
        .oneshot(get_auth("/tasks/view-my-tasks", &bond_token))
        .await.unwrap();
    assert_eq!(view2.status(), StatusCode::OK);
    let view2_body = json_body(view2).await;

    assert_eq!(view2_body["cache"]["hit"], true, "Second call must be cache hit");
    assert_eq!(view2_body["summary"]["total_assigned_tasks"], 3);

    println!("\n✅ Full validation workflow passed!");
    println!("\nFinal James Bond response:\n{}",
        serde_json::to_string_pretty(&view2_body).unwrap());
}
