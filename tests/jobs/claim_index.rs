use super::*;
use anyhow::{Context, Result, ensure};
use sea_orm::{QueryOrder, QuerySelect};
use sea_orm_migration::{MigratorTrait, SchemaManager};

#[tokio::test]
#[ignore = "requires PostgreSQL; run just test-db"]
async fn claim_index_round_trip_preserves_jobs_and_skips_the_locked_head() -> Result<()> {
    let database = TestDatabase::create().await?;
    let result = async {
        let db = &database.connection;
        let queue = PostgresQueue::new(db.clone());
        let finished = queued_job(&database).await?;
        let done = queue.claim(30, 120).await?.context("no initial job")?;
        ensure!(done.id == finished);
        queue.finish(&done, None).await?;
        queued_job(&database).await?;
        let running = queue.claim(60, 120).await?.context("no running job")?;
        let first = queued_job(&database).await?;
        let second = queued_job(&database).await?;

        let rows = || job::Entity::find().order_by_asc(job::Column::Id);
        let before = rows().all(db).await?;
        let migration = migration::Migrator::migrations()
            .into_iter()
            .find(|migration| migration.name() == "m20261227_000033_index_unfinished_jobs")
            .context("missing queue index migration")?;
        let transaction = db.begin().await?;
        let manager = SchemaManager::new(&transaction);
        migration.down(&manager).await?;
        ensure!(manager.has_index("jobs", "jobs_queue_ready").await?);
        ensure!(!manager.has_index("jobs", "jobs_queue_unfinished").await?);
        migration.up(&manager).await?;
        ensure!(!manager.has_index("jobs", "jobs_queue_ready").await?);
        ensure!(manager.has_index("jobs", "jobs_queue_unfinished").await?);
        transaction.commit().await?;
        ensure!(rows().all(db).await? == before);

        let blocker = db.begin().await?;
        job::Entity::find_by_id(first)
            .lock_exclusive()
            .one(&blocker)
            .await?
            .context("first job disappeared")?;
        let next = tokio::time::timeout(Duration::from_secs(5), queue.claim(30, 120)).await??;
        blocker.commit().await?;
        let next = next.context("locked head hid the next job")?;
        ensure!(next.id == second);
        let unlocked = queue
            .claim(30, 120)
            .await?
            .context("missing unlocked job")?;
        ensure!(unlocked.id == first);
        for claim in [running, next, unlocked] {
            queue.finish(&claim, None).await?;
        }
        ensure!(queue.claim(30, 120).await?.is_none());
        Ok(())
    }
    .await;
    database.finish().await?;
    result
}
