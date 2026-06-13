use deadpool_redis::{Config as RedisConfig, Pool, Runtime};
use redis::AsyncCommands;

/// Create a Redis connection pool.
pub fn create_pool(redis_url: &str) -> anyhow::Result<Pool> {
    let cfg = RedisConfig::from_url(redis_url);
    let pool = cfg.create_pool(Some(Runtime::Tokio1))?;
    Ok(pool)
}

/// Get a cached value by key.
pub async fn get(pool: &Pool, key: &str) -> anyhow::Result<Option<String>> {
    let mut conn = pool.get().await?;
    let val: Option<String> = conn.get(key).await?;
    Ok(val)
}

/// Set a cached value with TTL in seconds.
pub async fn set(pool: &Pool, key: &str, value: &str, ttl_secs: u64) -> anyhow::Result<()> {
    let mut conn = pool.get().await?;
    conn.set_ex::<_, _, ()>(key, value, ttl_secs).await?;
    Ok(())
}

/// Delete a cached key.
pub async fn del(pool: &Pool, key: &str) -> anyhow::Result<()> {
    let mut conn = pool.get().await?;
    conn.del::<_, ()>(key).await?;
    Ok(())
}

/// Build the Redis cache key for user tasks.
pub fn user_tasks_key(user_id: &uuid::Uuid) -> String {
    format!("tasks:user:{}", user_id)
}
