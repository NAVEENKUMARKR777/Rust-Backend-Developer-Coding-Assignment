use axum::{
    routing::{get, post},
    Router,
};

use crate::{
    handlers::{auth, dev, seed, tasks},
    AppState,
};

pub fn create_router(state: AppState) -> Router {
    Router::new()
        // ── Seed ──────────────────────────────────────────────────────────────
        .route("/seed/users", post(seed::seed_users))
        // ── Auth ──────────────────────────────────────────────────────────────
        .route("/auth/login", post(auth::login))
        .route("/auth/verify-2fa", post(auth::verify_2fa))
        // ── Tasks ─────────────────────────────────────────────────────────────
        .route("/tasks", post(tasks::create_task))
        .route("/tasks/assign", post(tasks::assign_tasks))
        .route("/tasks/view-my-tasks", get(tasks::view_my_tasks))
        // ── Dev (development only) ─────────────────────────────────────────
        .route("/dev/email-logs/latest", get(dev::get_latest_email_log))
        // ── Health check ──────────────────────────────────────────────────────
        .route("/health", get(health_check))
        .with_state(state)
}

async fn health_check() -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({ "status": "ok", "service": "task-manager-api" }))
}
