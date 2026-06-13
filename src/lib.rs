use deadpool_redis::Pool as RedisPool;
use sqlx::PgPool;

pub mod cache;
pub mod config;
pub mod db;
pub mod error;
pub mod handlers;
pub mod middleware;
pub mod models;
pub mod routes;

use config::Config;

/// Shared application state injected into every Axum handler.
#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub cache: RedisPool,
    pub config: Config,
}

/// Build and run the application server. Called from main.rs.
pub async fn run() -> anyhow::Result<()> {
    use std::net::SocketAddr;
    use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

    dotenvy::dotenv().ok();

    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "task_manager_api=debug,tower_http=debug".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let config = Config::from_env()?;
    tracing::info!("Starting task-manager-api on {}:{}", config.server_host, config.server_port);

    tracing::info!("Connecting to PostgreSQL...");
    let db_pool = db::create_pool(&config.database_url).await?;

    tracing::info!("Running database migrations...");
    db::run_migrations(&db_pool).await?;
    tracing::info!("Migrations complete.");

    tracing::info!("Connecting to Redis...");
    let redis_pool = cache::create_pool(&config.redis_url)?;
    match redis_pool.get().await {
        Ok(_) => tracing::info!("Redis connection established."),
        Err(e) => tracing::warn!("Redis unavailable (caching will degrade gracefully): {}", e),
    }

    let state = AppState {
        db: db_pool,
        cache: redis_pool,
        config: config.clone(),
    };

    let app = routes::create_router(state);

    let addr: SocketAddr = format!("{}:{}", config.server_host, config.server_port).parse()?;
    tracing::info!("Listening on http://{}", addr);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}
