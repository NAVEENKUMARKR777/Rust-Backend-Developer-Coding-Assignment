use axum::{extract::{Query, State}, http::StatusCode, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{AppState, error::AppError};

#[derive(sqlx::FromRow)]
struct EmailLogRow {
    id: Uuid,
    recipient: String,
    subject: String,
    body: String,
    sent_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct EmailLogQuery {
    /// Optionally filter by recipient email address.
    pub email: Option<String>,
}

/// GET /dev/email-logs/latest?email=<optional>
///
/// Development-only endpoint: returns the most recently sent email log entry.
/// Use this to retrieve the 2FA verification code without real SMTP.
/// Optionally filter by ?email=user@example.com to get a specific user's code.
pub async fn get_latest_email_log(
    State(state): State<AppState>,
    Query(query): Query<EmailLogQuery>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    let log = if let Some(email) = query.email {
        sqlx::query_as::<_, EmailLogRow>(
            "SELECT id, recipient, subject, body, sent_at
             FROM email_logs
             WHERE recipient = $1
             ORDER BY sent_at DESC
             LIMIT 1"
        )
        .bind(email)
        .fetch_optional(&state.db)
        .await?
    } else {
        sqlx::query_as::<_, EmailLogRow>(
            "SELECT id, recipient, subject, body, sent_at
             FROM email_logs
             ORDER BY sent_at DESC
             LIMIT 1"
        )
        .fetch_optional(&state.db)
        .await?
    };

    let log = log.ok_or_else(|| AppError::NotFound("No email logs found".into()))?;

    Ok((
        StatusCode::OK,
        Json(json!({
            "id": log.id,
            "recipient": log.recipient,
            "subject": log.subject,
            "body": log.body,
            "sent_at": log.sent_at
        })),
    ))
}
