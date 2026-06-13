use axum::{extract::State, http::StatusCode, Json};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    AppState,
    cache,
    error::AppError,
    middleware::auth::Claims,
};

// ─── Private DB row type ─────────────────────────────────────────────────────

#[derive(sqlx::FromRow)]
struct TaskRow {
    id: Uuid,
    title: String,
    description: Option<String>,
    status: String,
    priority: String,
    created_at: DateTime<Utc>,
    assigned_to_email: Option<String>,
}

// ─── Request types ────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct CreateTaskRequest {
    pub title: String,
    pub description: Option<String>,
    pub priority: String,
}

#[derive(Debug, Deserialize)]
pub struct AssignTasksRequest {
    pub task_ids: Vec<Uuid>,
    pub user_id: Uuid,
}

// ─── Cached response type ─────────────────────────────────────────────────────

#[derive(Debug, Serialize, Deserialize, Clone)]
struct TaskResponse {
    id: Uuid,
    title: String,
    description: Option<String>,
    status: String,
    priority: String,
    assigned_to: Option<String>,
    created_at: DateTime<Utc>,
}

// ─── POST /tasks ──────────────────────────────────────────────────────────────

/// Create a new task. Admin only.
pub async fn create_task(
    State(state): State<AppState>,
    claims: Claims,
    Json(payload): Json<CreateTaskRequest>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    if claims.role != "admin" {
        return Err(AppError::Forbidden("Only admins can create tasks".into()));
    }

    let priority = payload.priority.to_lowercase();
    if !["high", "medium", "low"].contains(&priority.as_str()) {
        return Err(AppError::BadRequest(
            "priority must be 'high', 'medium', or 'low'".into(),
        ));
    }

    let task_id: Uuid = sqlx::query_scalar(
        "INSERT INTO tasks (id, title, description, status, priority, created_by_id, created_at, updated_at)
         VALUES (uuid_generate_v4(), $1, $2, 'todo', $3, $4, NOW(), NOW())
         RETURNING id"
    )
    .bind(&payload.title)
    .bind(&payload.description)
    .bind(&priority)
    .bind(claims.user_id())
    .fetch_one(&state.db)
    .await?;

    tracing::info!("Task created: {} by admin {}", task_id, claims.email);

    Ok((
        StatusCode::CREATED,
        Json(json!({ "message": "Task created", "task_id": task_id })),
    ))
}

// ─── POST /tasks/assign ───────────────────────────────────────────────────────

/// Assign one or more tasks to a user. Admin only.
/// Invalidates the target user's Redis task cache.
pub async fn assign_tasks(
    State(state): State<AppState>,
    claims: Claims,
    Json(payload): Json<AssignTasksRequest>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    if claims.role != "admin" {
        return Err(AppError::Forbidden("Only admins can assign tasks".into()));
    }

    // Verify target user exists
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE id = $1")
        .bind(payload.user_id)
        .fetch_one(&state.db)
        .await?;

    if exists == 0 {
        return Err(AppError::NotFound("Target user not found".into()));
    }

    let mut assigned_count: u64 = 0;
    for task_id in &payload.task_ids {
        let rows = sqlx::query(
            "UPDATE tasks SET assigned_to_id = $1, updated_at = NOW() WHERE id = $2"
        )
        .bind(payload.user_id)
        .bind(task_id)
        .execute(&state.db)
        .await?
        .rows_affected();

        assigned_count += rows;
    }

    // Invalidate Redis cache for the target user
    let cache_key = cache::user_tasks_key(&payload.user_id);
    if let Err(e) = cache::del(&state.cache, &cache_key).await {
        tracing::warn!("Cache invalidation failed (non-fatal): {}", e);
    }

    tracing::info!(
        "Admin {} assigned {} tasks to user {}",
        claims.email, assigned_count, payload.user_id
    );

    Ok((
        StatusCode::OK,
        Json(json!({
            "message": "Tasks assigned",
            "assigned_count": assigned_count,
            "user_id": payload.user_id
        })),
    ))
}

// ─── GET /tasks/view-my-tasks ─────────────────────────────────────────────────

/// Return tasks assigned to the currently authenticated user.
/// Uses Redis per-user cache (TTL 5 min). Includes cache.hit metadata.
pub async fn view_my_tasks(
    State(state): State<AppState>,
    claims: Claims,
) -> Result<(StatusCode, Json<Value>), AppError> {
    let user_id = claims.user_id();
    let cache_key = cache::user_tasks_key(&user_id);

    // ── Try cache first ──
    match cache::get(&state.cache, &cache_key).await {
        Ok(Some(cached)) => {
            if let Ok(mut payload) = serde_json::from_str::<Value>(&cached) {
                if let Some(cache_obj) = payload.get_mut("cache") {
                    cache_obj["hit"] = json!(true);
                }
                tracing::debug!("Cache HIT for user {}", user_id);
                return Ok((StatusCode::OK, Json(payload)));
            }
        }
        Ok(None) => {} // Cache miss — fall through to DB
        Err(e) => {
            tracing::warn!("Redis unavailable, falling back to DB: {}", e);
        }
    }

    // ── DB fetch ──
    let rows = sqlx::query_as::<_, TaskRow>(
        r#"SELECT t.id, t.title, t.description, t.status, t.priority,
                  t.created_at, u.email AS assigned_to_email
           FROM tasks t
           LEFT JOIN users u ON u.id = t.assigned_to_id
           WHERE t.assigned_to_id = $1
           ORDER BY
               CASE t.priority WHEN 'high' THEN 1 WHEN 'medium' THEN 2 ELSE 3 END,
               t.created_at ASC"#
    )
    .bind(user_id)
    .fetch_all(&state.db)
    .await?;

    let tasks: Vec<TaskResponse> = rows
        .into_iter()
        .map(|row| TaskResponse {
            id: row.id,
            title: row.title,
            description: row.description,
            status: row.status,
            priority: row.priority,
            assigned_to: row.assigned_to_email,
            created_at: row.created_at,
        })
        .collect();

    let total = tasks.len();

    let response_body = json!({
        "user": { "email": claims.email, "role": claims.role },
        "tasks": tasks,
        "summary": { "total_assigned_tasks": total },
        "cache": { "hit": false }
    });

    // ── Populate cache (5-minute TTL) ──
    if let Ok(serialized) = serde_json::to_string(&response_body) {
        if let Err(e) = cache::set(&state.cache, &cache_key, &serialized, 300).await {
            tracing::warn!("Cache write failed (non-fatal): {}", e);
        }
    }

    tracing::debug!("Cache MISS for user {} — {} tasks from DB", user_id, total);

    Ok((StatusCode::OK, Json(response_body)))
}
