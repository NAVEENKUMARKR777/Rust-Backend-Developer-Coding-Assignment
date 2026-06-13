#[tokio::main]
async fn main() -> anyhow::Result<()> {
    task_manager_api::run().await
}
