use axum::{extract::State, http::StatusCode, Json};
use argon2::{Argon2, PasswordHasher};
use argon2::password_hash::{SaltString, rand_core::OsRng};
use serde::Serialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{AppState, error::AppError};

#[derive(Serialize)]
struct SeededUser {
    email: String,
    role: String,
    user_id: Uuid,
    status: &'static str,
}

/// POST /seed/users
///
/// Creates two seed users for the validation flow:
///   - Admin  (admin@example.com / admin123)
///   - James Bond (jamesbond@example.com / bond007)
///
/// Idempotent — calling twice will not duplicate users.
/// Returns user_id for each user to facilitate the POST /tasks/assign workflow.
pub async fn seed_users(State(state): State<AppState>) -> Result<(StatusCode, Json<Value>), AppError> {
    let argon2 = Argon2::default();

    let seeds = vec![
        ("Admin User", "admin@example.com", "admin123", "admin"),
        ("James Bond", "jamesbond@example.com", "bond007", "staff"),
    ];

    let mut users: Vec<SeededUser> = vec![];

    for (full_name, email, password, role) in seeds {
        // Check if user already exists
        let existing_id: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM users WHERE email = $1"
        )
        .bind(email)
        .fetch_optional(&state.db)
        .await?;

        if let Some(id) = existing_id {
            users.push(SeededUser { email: email.into(), role: role.into(), user_id: id, status: "existing" });
            continue;
        }

        // Hash password with Argon2id
        let salt = SaltString::generate(&mut OsRng);
        let hash = argon2
            .hash_password(password.as_bytes(), &salt)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("Password hashing failed: {}", e)))?
            .to_string();

        let new_id: Uuid = sqlx::query_scalar(
            "INSERT INTO users (id, full_name, email, hashed_password, role, created_at, updated_at)
             VALUES (uuid_generate_v4(), $1, $2, $3, $4, NOW(), NOW())
             RETURNING id"
        )
        .bind(full_name)
        .bind(email)
        .bind(&hash)
        .bind(role)
        .fetch_one(&state.db)
        .await?;

        users.push(SeededUser { email: email.into(), role: role.into(), user_id: new_id, status: "created" });
        tracing::info!("Seeded user: {} ({}) id={}", email, role, new_id);
    }

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "message": "Seed complete",
            "users": users
        })),
    ))
}
