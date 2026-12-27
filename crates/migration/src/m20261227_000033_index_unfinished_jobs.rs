use super::m20261013_000011_create_jobs::Jobs;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Pending work and expired leases share the same claim order.
        manager
            .create_index(
                Index::create()
                    .name("jobs_queue_unfinished")
                    .table(Jobs::Table)
                    .col(Alias::new("queue"))
                    .col(Jobs::AvailableAt)
                    .col(Jobs::Id)
                    .and_where(Expr::col(Jobs::FinishedAt).is_null())
                    .to_owned(),
            )
            .await?;
        manager
            .drop_index(
                Index::drop()
                    .table(Jobs::Table)
                    .name("jobs_queue_ready")
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_index(
                Index::create()
                    .name("jobs_queue_ready")
                    .table(Jobs::Table)
                    .col(Alias::new("queue"))
                    .col(Jobs::AvailableAt)
                    .col(Jobs::Id)
                    .and_where(Expr::col(Jobs::State).eq("pending"))
                    .to_owned(),
            )
            .await?;
        manager
            .drop_index(
                Index::drop()
                    .table(Jobs::Table)
                    .name("jobs_queue_unfinished")
                    .to_owned(),
            )
            .await
    }
}
