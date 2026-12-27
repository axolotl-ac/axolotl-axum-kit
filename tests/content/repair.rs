use super::{files::uploaded, fixture::Fixture};
use application::{
    config::SecretString,
    posts::{POST_SEARCH_JOB, PostPublication, PostState, SavePost, entities::post},
    profiles::PROFILE_SEARCH_JOB,
    search::SearchSettings,
};
use jobs::{TraceContext, entities::job};
use kit::bootstrap::bootstrap;
use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, Set};
use std::collections::HashSet;
use test_support::TestDatabase;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires PostgreSQL; run just test-content"]
async fn overlapping_repairs_advance_past_stalled_jobs_without_losing_edits() -> anyhow::Result<()>
{
    let database = TestDatabase::create().await?;
    let mut settings = crate::support::settings(&database)?;
    // Keep the indexer stopped. Repair only needs PostgreSQL.
    settings.post_search = Some(SearchSettings {
        endpoint: "http://127.0.0.1:1/".parse()?,
        api_key: SecretString::new("local-test"),
        index: "posts".into(),
        allow_http: true,
    });
    let app = bootstrap(&settings).await?;
    let (owner, _) = database.verified_account(&app.identity).await?;
    let org = app
        .organizations
        .create_organization(&owner, "Example".into())
        .await?;
    let now = chrono::Utc::now();
    post::Entity::insert_many((0..101).map(|i| post::ActiveModel {
        id: Set(Uuid::now_v7()),
        organization_id: Set(org.id),
        author_id: Set(owner.account_id()),
        title: Set(format!("Article {i}")),
        body: Set("First revision".into()),
        state: Set(PostState::Published),
        version: Set(1),
        created_at: Set(now),
        updated_at: Set(now),
        search_reconciled_at: Set(None),
    }))
    .exec(&database.connection)
    .await?;

    assert_eq!(app.posts.repair_search().await?, 100);
    let running = app.queue.claim(30, 120).await?.unwrap();
    let (a, b) = tokio::try_join!(app.posts.repair_search(), app.posts.repair_search())?;
    assert_eq!(a + b, 1);
    assert_eq!(app.posts.repair_search().await?, 0);
    let jobs = || job::Entity::find().filter(job::Column::Kind.eq(POST_SEARCH_JOB));
    let queued = jobs().all(&database.connection).await?;
    let distinct: HashSet<_> = queued
        .iter()
        .map(|row| row.payload["post_id"].as_str().unwrap())
        .collect();
    assert_eq!((queued.len(), distinct.len()), (101, 101));

    let running_post = serde_json::from_value(running.payload["post_id"].clone())?;
    app.posts
        .update_post(
            &owner,
            org.id,
            running_post,
            SavePost {
                title: "Edited".into(),
                body: "Second revision".into(),
                state: PostPublication::Published,
                attachment_ids: vec![],
                expected_version: 1,
            },
            TraceContext::default(),
        )
        .await?;
    assert_eq!(jobs().count(&database.connection).await?, 102);
    app.queue.finish(&running, None).await?;
    assert_eq!(app.posts.repair_search().await?, 0);
    let failed = app.queue.claim(30, 120).await?.unwrap();
    app.queue
        .finish(&failed, Some(("test_failure", false)))
        .await?;
    assert_eq!(app.posts.repair_search().await?, 1);
    app.close().await?;
    database.finish().await
}

#[tokio::test]
#[ignore = "requires PostgreSQL, SeaweedFS, and Meilisearch; run just test-content"]
async fn repair_skips_active_file_and_profile_jobs_until_completion() -> anyhow::Result<()> {
    let f = Fixture::new(true, false).await?;
    uploaded(&f, f.organization_id).await?;
    f.profile(&f.writer, "Writer").await?;
    assert_eq!(f.app.files.repair_search().await?, 0);
    assert_eq!(f.app.profiles.repair_search().await?, 0);
    f.drain().await?;
    assert_eq!(f.app.files.repair_search().await?, 1);
    assert_eq!(f.app.profiles.repair_search().await?, 1);
    assert_eq!(f.app.files.repair_search().await?, 0);
    assert_eq!(f.app.profiles.repair_search().await?, 0);
    f.finish().await
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run just test-content"]
async fn disabled_profile_search_skips_membership_jobs() -> anyhow::Result<()> {
    let f = Fixture::new(false, false).await?;
    f.profile(&f.owner, "Owner").await?;
    f.profile(&f.writer, "Writer").await?;
    let organizations = &f.app.organizations;
    let org = organizations
        .create_organization(&f.owner, "Second team".into())
        .await?;
    organizations
        .add_member(&f.owner, org.id, f.writer.account_id())
        .await?;
    organizations
        .remove_member(&f.owner, org.id, f.writer.account_id())
        .await?;
    let jobs = job::Entity::find()
        .filter(job::Column::Kind.eq(PROFILE_SEARCH_JOB))
        .count(&f.database.connection)
        .await?;
    assert_eq!(jobs, 0);
    f.finish().await
}
