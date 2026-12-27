use super::*;
use application::config::SecretString;
use jobs::{JobError, JobState, WorkerSettings};
use kit::{bootstrap::connect_database, config::DatabaseSettings};
use sea_orm::{ExprTrait, QueryOrder, QuerySelect, sea_query::Func};

#[tokio::test]
#[ignore = "requires PostgreSQL; run just test-db"]
async fn expired_claims_cannot_write_after_a_row_lock_wait() -> anyhow::Result<()> {
    let database = TestDatabase::create().await?;
    let queue = PostgresQueue::new(database.connection.clone());
    for _ in 0..3 {
        queued_job(&database).await?;
    }
    let completion = queue.claim(3, 3).await?.unwrap();
    let renewal = queue.claim(3, 15).await?.unwrap();
    let deferral = queue.claim(3, 15).await?.unwrap();
    let blocker = database.connection.begin().await?;
    let rows = || job::Entity::find().order_by_asc(job::Column::Id);
    let before = rows().lock_exclusive().all(&blocker).await?;
    let release = async {
        database.wait_for_blocked_queries("%jobs%", 3).await?;
        // Keep the rows unchanged. Only database time invalidates these claims.
        tokio::time::timeout(Duration::from_secs(10), async {
            while job::Entity::find()
                .filter(Expr::col(job::Column::LeaseUntil).gt(Func::cust("clock_timestamp")))
                .count(&database.connection)
                .await?
                != 0
            {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            anyhow::Ok(())
        })
        .await??;
        blocker.commit().await?;
        anyhow::Ok(())
    };
    let (finished, renewed, deferred, released) = tokio::join!(
        queue.finish(&completion, None),
        queue.heartbeat(&renewal, 6),
        queue.defer_retry(&deferral, 3600),
        release,
    );
    released?;
    for result in [finished, renewed, deferred] {
        assert!(matches!(result, Err(JobError::LeaseLost)), "{result:?}");
    }
    assert_eq!(rows().all(&database.connection).await?, before);
    assert_eq!(
        job_attempt::Entity::find()
            .filter(job_attempt::Column::FinishedAt.is_null())
            .count(&database.connection)
            .await?,
        3
    );
    database.finish().await
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run just test-db"]
async fn renewal_allows_the_handler_to_release_the_last_connection() -> anyhow::Result<()> {
    let database = TestDatabase::create().await?;
    let pool = connect_database(&DatabaseSettings {
        url: SecretString::new(database.url.clone()),
        max_connections: 1,
    })
    .await?;
    let queue = PostgresQueue::new(pool.clone());
    let id = queued_job(&database).await?;
    let settings = WorkerSettings {
        concurrency: 1,
        lease_seconds: 6,
        execution_seconds: 15,
        ..Default::default()
    };
    let claim = queue
        .claim(settings.lease_seconds, settings.execution_seconds)
        .await?
        .unwrap();
    let transaction = pool.begin().await?;
    jobs::run_one(&queue, claim, settings, async move {
        // The first renewal must wait on this transaction at the two-second mark.
        tokio::time::sleep(Duration::from_millis(2300)).await;
        transaction.commit().await.unwrap();
        Ok(())
    })
    .await?;
    assert_eq!(
        job::Entity::find_by_id(id)
            .one(&database.connection)
            .await?
            .unwrap()
            .state,
        JobState::Succeeded
    );
    pool.close().await?;
    database.finish().await
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run just test-db"]
async fn stalled_renewal_stops_polling_the_handler_at_lease_expiry() -> anyhow::Result<()> {
    let database = TestDatabase::create().await?;
    let queue = PostgresQueue::new(database.connection.clone());
    let id = queued_job(&database).await?;
    let settings = WorkerSettings {
        lease_seconds: 3,
        execution_seconds: 15,
        ..Default::default()
    };
    let claim = queue
        .claim(settings.lease_seconds, settings.execution_seconds)
        .await?
        .unwrap();
    let blocker = database.connection.begin().await?;
    job::Entity::find_by_id(id)
        .lock_exclusive()
        .one(&blocker)
        .await?;
    let handler = async {
        tokio::time::sleep(Duration::from_secs(5)).await;
        panic!("handler ran after the last confirmed lease");
    };
    let (outcome, waiting) = tokio::join!(
        jobs::run_one(&queue, claim, settings, handler),
        database.wait_for_blocked_queries("%jobs%", 1),
    );
    blocker.commit().await?;
    waiting?;
    assert!(matches!(outcome, Err(JobError::LeaseLost)));
    database.finish().await
}
