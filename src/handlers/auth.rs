use axum::{extract::State, http::StatusCode, Json};
use argon2::{Argon2, PasswordVerifier};
use argon2::password_hash::{PasswordHash, SaltString, rand_core::OsRng};
use argon2::PasswordHasher;
use chrono::{DateTime, Utc};
use jsonwebtoken::{encode, EncodingKey, Header};
use rand::Rng;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{AppState, error::AppError, middleware::auth::Claims};

// ─── Private DB row types ────────────────────────────────────────────────────

#[derive(sqlx::FromRow)]
struct UserCreds {
    id: Uuid,
    hashed_password: String,
}

#[derive(sqlx::FromRow)]
struct ChallengeRow {
    id: Uuid,
    user_id: Uuid,
    code_hash: String,
    expires_at: DateTime<Utc>,
    used: bool,
    email: String,
    role: String,
    full_name: String,
}

// ─── Request types ───────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct Verify2faRequest {
    pub challenge_id: Uuid,
    pub code: String,
}

// ─── Handlers ────────────────────────────────────────────────────────────────

/// POST /auth/login
///
/// Step 1 of 2FA:
///  1. Validate email + password.
///  2. Generate a 6-digit OTP, hash it with Argon2, store as a login_challenge.
///  3. Write a dev email_log row so the OTP can be retrieved without real SMTP.
///  4. Return the challenge_id (NOT a JWT yet).
pub async fn login(
    State(state): State<AppState>,
    Json(payload): Json<LoginRequest>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    // 1. Fetch user credentials
    let user = sqlx::query_as::<_, UserCreds>(
        "SELECT id, hashed_password FROM users WHERE email = $1"
    )
    .bind(&payload.email)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::Unauthorized("Invalid credentials".into()))?;

    // 2. Verify password
    let parsed_hash = PasswordHash::new(&user.hashed_password)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("Hash parse error: {}", e)))?;

    Argon2::default()
        .verify_password(payload.password.as_bytes(), &parsed_hash)
        .map_err(|_| AppError::Unauthorized("Invalid credentials".into()))?;

    // 3. Generate 6-digit OTP
    let otp: String = {
        let mut rng = rand::thread_rng();
        format!("{:06}", rng.gen_range(100_000..=999_999))
    };

    // 4. Hash OTP with Argon2 before persisting (never store plaintext OTPs)
    let argon2 = Argon2::default();
    let salt = SaltString::generate(&mut OsRng);
    let otp_hash = argon2
        .hash_password(otp.as_bytes(), &salt)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("OTP hashing failed: {}", e)))?
        .to_string();

    // 5. Persist challenge
    let expires_at = Utc::now() + chrono::Duration::minutes(state.config.otp_expiry_minutes);

    let challenge_id: Uuid = sqlx::query_scalar(
        "INSERT INTO login_challenges (id, user_id, code_hash, expires_at, used, created_at)
         VALUES (uuid_generate_v4(), $1, $2, $3, false, NOW())
         RETURNING id"
    )
    .bind(user.id)
    .bind(&otp_hash)
    .bind(expires_at)
    .fetch_one(&state.db)
    .await?;

    // 6. Write dev email_log
    let body = format!(
        "Your verification code is: {otp}\n\nExpires in {} minutes.",
        state.config.otp_expiry_minutes
    );
    sqlx::query(
        "INSERT INTO email_logs (id, recipient, subject, body, sent_at)
         VALUES (uuid_generate_v4(), $1, $2, $3, NOW())"
    )
    .bind(&payload.email)
    .bind("Your 2FA Verification Code")
    .bind(&body)
    .execute(&state.db)
    .await?;

    // Log to stdout for easy dev access
    tracing::info!("2FA OTP for {}: {}", payload.email, otp);

    Ok((
        StatusCode::OK,
        Json(json!({
            "message": "2FA challenge created. Check /dev/email-logs/latest for your code.",
            "challenge_id": challenge_id
        })),
    ))
}

/// POST /auth/verify-2fa
///
/// Step 2 of 2FA:
///  1. Load the challenge, check not expired, not already used.
///  2. Verify submitted code against the stored Argon2 hash.
///  3. Mark challenge as used (single-use enforcement).
///  4. Issue a signed JWT.
pub async fn verify_2fa(
    State(state): State<AppState>,
    Json(payload): Json<Verify2faRequest>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    // 1. Load challenge + user info via JOIN
    let challenge = sqlx::query_as::<_, ChallengeRow>(
        r#"SELECT lc.id, lc.user_id, lc.code_hash, lc.expires_at, lc.used,
                  u.email, u.role, u.full_name
           FROM login_challenges lc
           JOIN users u ON u.id = lc.user_id
           WHERE lc.id = $1"#
    )
    .bind(payload.challenge_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Challenge not found".into()))?;

    // 2. Check single-use
    if challenge.used {
        return Err(AppError::Unauthorized("Code has already been used".into()));
    }

    // 3. Check expiry
    if Utc::now() > challenge.expires_at {
        return Err(AppError::Unauthorized("Code has expired".into()));
    }

    // 4. Verify OTP hash
    let parsed_hash = PasswordHash::new(&challenge.code_hash)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("Hash parse error: {}", e)))?;

    Argon2::default()
        .verify_password(payload.code.as_bytes(), &parsed_hash)
        .map_err(|_| AppError::Unauthorized("Invalid verification code".into()))?;

    // 5. Mark as used
    sqlx::query("UPDATE login_challenges SET used = true WHERE id = $1")
        .bind(challenge.id)
        .execute(&state.db)
        .await?;

    // 6. Issue JWT
    let exp = (Utc::now() + chrono::Duration::hours(state.config.jwt_expiry_hours)).timestamp() as usize;

    let claims = Claims {
        sub: challenge.user_id.to_string(),
        email: challenge.email.clone(),
        role: challenge.role.clone(),
        exp,
    };

    let token = encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(state.config.jwt_secret.as_bytes()),
    )
    .map_err(|e| AppError::Internal(anyhow::anyhow!("JWT sign failed: {}", e)))?;

    tracing::info!("JWT issued for user: {}", challenge.email);

    Ok((
        StatusCode::OK,
        Json(json!({
            "message": "Authentication successful",
            "access_token": token,
            "token_type": "Bearer",
            "user": {
                "email": challenge.email,
                "full_name": challenge.full_name,
                "role": challenge.role
            }
        })),
    ))
}
