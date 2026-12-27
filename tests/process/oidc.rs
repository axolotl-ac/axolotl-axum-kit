use super::*;
use jobs::{JobState, TraceContext, entities::job};
use sea_orm::TransactionTrait;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[tokio::test]
#[ignore = "requires PostgreSQL and Mailpit; run just test-process"]
async fn only_api_startup_depends_on_oidc_discovery() -> Result<()> {
    let database = TestDatabase::create().await?;
    let mut environment = ProcessEnvironment::new(&database)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let issuer = format!("http://{}", listener.local_addr()?);
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let provider = axum::Router::new().fallback(move || async move {
        count.fetch_add(1, Ordering::Relaxed);
        StatusCode::SERVICE_UNAVAILABLE
    });
    let server = tokio::spawn(async move { axum::serve(listener, provider).await });
    environment.values.insert(
        "OIDC_PROVIDERS".into(),
        json!([{
            "name":"offline", "issuer":issuer, "client_id":"test",
            "client_secret":"test-only-provider-secret",
            "redirect_url":"http://localhost:3000/api/v1/auth/oidc/offline/callback"
        }])
        .to_string(),
    );

    let mut api = environment.start(env!("CARGO_BIN_EXE_api"), Some("127.0.0.1:0"))?;
    let status = tokio::time::timeout(Duration::from_secs(15), api.child.wait()).await??;
    assert!(!status.success());
    let discovery_requests = requests.load(Ordering::Relaxed);
    assert!(discovery_requests > 0);

    let mut manage =
        environment.start_with_arguments(env!("CARGO_BIN_EXE_manage"), &["cleanup"], None)?;
    assert!(
        tokio::time::timeout(Duration::from_secs(15), manage.child.wait())
            .await??
            .success()
    );
    let transaction = database.connection.begin().await?;
    let job_id = Uuid::now_v7();
    jobs::enqueue(
        &transaction,
        job_id,
        application::profiles::PROFILE_SEARCH_JOB,
        &json!({"account_id":Uuid::now_v7()}),
        TraceContext::default(),
    )
    .await?;
    transaction.commit().await?;
    let mut worker = environment.start(env!("CARGO_BIN_EXE_worker"), None)?;
    let mut maintenance = environment.start(env!("CARGO_BIN_EXE_maintenance"), None)?;
    tokio::time::timeout(Duration::from_secs(25), async {
        loop {
            ensure!(
                worker.child.try_wait()?.is_none() && maintenance.child.try_wait()?.is_none(),
                "background process exited"
            );
            let succeeded = job::Entity::find().filter(job::Column::State.eq(JobState::Succeeded));
            if succeeded
                .clone()
                .filter(job::Column::Id.eq(job_id))
                .one(&database.connection)
                .await?
                .is_some()
                && succeeded
                    .filter(job::Column::Queue.eq("maintenance"))
                    .one(&database.connection)
                    .await?
                    .is_some()
            {
                return anyhow::Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await??;
    worker.stop().await?;
    maintenance.stop().await?;
    assert_eq!(requests.load(Ordering::Relaxed), discovery_requests);
    server.abort();
    database.finish().await
}
