use super::{entities::organization, repository, validation::normalize_name};
use crate::{
    ApplicationError, ApplicationResult,
    authorization::{Action, Authorization},
    identity::{AuthenticatedSession, lock_authenticated_account},
    pagination::{Page, PageRequest},
};
use sea_orm::{DatabaseConnection, DatabaseTransaction, TransactionTrait, sea_query::LockType};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Clone)]
pub struct OrganizationService {
    pub(super) database: DatabaseConnection,
    pub(super) authorization: Arc<Authorization>,
    profile_search_enabled: bool,
}

pub struct OrganizationSummary {
    pub id: Uuid,
    pub name: String,
    pub owner_id: Uuid,
    pub version: i64,
}
impl From<organization::Model> for OrganizationSummary {
    fn from(organization: organization::Model) -> Self {
        Self {
            id: organization.id,
            name: organization.name,
            owner_id: organization.owner_id,
            version: organization.version,
        }
    }
}

impl OrganizationService {
    pub fn new(
        database: DatabaseConnection,
        authorization: Arc<Authorization>,
        profile_search_enabled: bool,
    ) -> Self {
        Self {
            database,
            authorization,
            profile_search_enabled,
        }
    }

    pub(super) async fn membership_changed(
        &self,
        transaction: &DatabaseTransaction,
        account_id: Uuid,
    ) -> ApplicationResult<()> {
        if self.profile_search_enabled {
            crate::profiles::membership_changed(transaction, account_id).await?;
        }
        Ok(())
    }

    #[tracing::instrument(skip_all, fields(account_id = %actor.account_id()))]
    pub async fn create_organization(
        &self,
        actor: &AuthenticatedSession,
        name: String,
    ) -> ApplicationResult<OrganizationSummary> {
        let transaction = self.database.begin().await?;
        let organization = self
            .create_organization_in_transaction(&transaction, actor, name)
            .await?;
        transaction.commit().await?;
        Ok(organization)
    }

    pub async fn create_organization_in_transaction(
        &self,
        transaction: &DatabaseTransaction,
        actor: &AuthenticatedSession,
        name: String,
    ) -> ApplicationResult<OrganizationSummary> {
        let name = normalize_name(&name)?;
        lock_authenticated_account(transaction, actor, &self.authorization, false).await?;
        let organization =
            repository::insert_organization(transaction, name, actor.account_id()).await?;
        self.membership_changed(transaction, actor.account_id())
            .await?;
        Ok(organization.into())
    }

    pub async fn get_organization(
        &self,
        actor: &AuthenticatedSession,
        organization_id: Uuid,
    ) -> ApplicationResult<OrganizationSummary> {
        let transaction = self.database.begin().await?;
        let organization = self
            .require_member_for_read_in_transaction(&transaction, actor, organization_id)
            .await?;
        transaction.commit().await?;
        Ok(organization)
    }

    /// Hold membership stable while other members read. Never upgrade this lock to write.
    pub async fn require_member_for_read_in_transaction(
        &self,
        transaction: &DatabaseTransaction,
        actor: &AuthenticatedSession,
        organization_id: Uuid,
    ) -> ApplicationResult<OrganizationSummary> {
        self.require_member(transaction, actor, organization_id, LockType::Share)
            .await
    }

    /// Take the write lock before any domain mutation.
    pub async fn require_member_in_transaction(
        &self,
        transaction: &DatabaseTransaction,
        actor: &AuthenticatedSession,
        organization_id: Uuid,
    ) -> ApplicationResult<OrganizationSummary> {
        self.require_member(transaction, actor, organization_id, LockType::NoKeyUpdate)
            .await
    }

    async fn require_member(
        &self,
        transaction: &DatabaseTransaction,
        actor: &AuthenticatedSession,
        organization_id: Uuid,
        lock: LockType,
    ) -> ApplicationResult<OrganizationSummary> {
        let account =
            lock_authenticated_account(transaction, actor, &self.authorization, false).await?;
        let organization = repository::lock_organization(transaction, organization_id, lock)
            .await?
            .ok_or(ApplicationError::NotFound)?;
        let member = repository::is_member(transaction, organization.id, account.id).await?;
        if !member {
            return Err(ApplicationError::NotFound);
        }
        self.authorization.require(
            crate::identity::service::principal(&account),
            Action::ReadOrganization,
            organization.id,
            organization.owner_id,
            member,
        )?;
        Ok(organization.into())
    }

    pub async fn list_organizations(
        &self,
        actor: &AuthenticatedSession,
        limit: Option<u64>,
        cursor: Option<&str>,
    ) -> ApplicationResult<Page<OrganizationSummary>> {
        let scope = format!("organizations:{}", actor.account_id());
        let page = PageRequest::parse(limit, cursor, &scope)?;
        let transaction = self.database.begin().await?;
        lock_authenticated_account(&transaction, actor, &self.authorization, false).await?;
        let organizations =
            repository::list_for_member(&transaction, actor.account_id(), page).await?;
        transaction.commit().await?;
        Ok(Page::from_rows(
            organizations
                .into_iter()
                .map(OrganizationSummary::from)
                .collect(),
            page,
            &scope,
            |organization| organization.id,
        ))
    }

    #[tracing::instrument(skip_all, fields(account_id = %actor.account_id(), organization_id = %organization_id))]
    pub async fn rename_organization(
        &self,
        actor: &AuthenticatedSession,
        organization_id: Uuid,
        expected_version: i64,
        name: String,
    ) -> ApplicationResult<OrganizationSummary> {
        let name = normalize_name(&name)?;
        let transaction = self.database.begin().await?;
        let organization = self
            .require_owner_in_transaction(&transaction, actor, organization_id, false)
            .await?;
        if organization.version != expected_version {
            return Err(ApplicationError::Conflict);
        }
        let updated = repository::rename_organization(&transaction, organization, name).await?;
        transaction.commit().await?;
        Ok(updated.into())
    }

    pub(crate) async fn require_owner_in_transaction(
        &self,
        transaction: &DatabaseTransaction,
        actor: &AuthenticatedSession,
        organization_id: Uuid,
        require_recent_authentication: bool,
    ) -> ApplicationResult<organization::Model> {
        let account = lock_authenticated_account(
            transaction,
            actor,
            &self.authorization,
            require_recent_authentication,
        )
        .await?;
        let organization =
            repository::lock_organization(transaction, organization_id, LockType::NoKeyUpdate)
                .await?
                .ok_or(ApplicationError::NotFound)?;
        let member = repository::is_member(transaction, organization.id, account.id).await?;
        if !member {
            return Err(ApplicationError::NotFound);
        }
        self.authorization.require(
            crate::identity::service::principal(&account),
            Action::ManageOrganization,
            organization.id,
            organization.owner_id,
            member,
        )?;
        Ok(organization)
    }

    pub(crate) async fn read_for_api_client(
        &self,
        transaction: &DatabaseTransaction,
        organization_id: Uuid,
    ) -> ApplicationResult<OrganizationSummary> {
        repository::find_organization(transaction, organization_id)
            .await?
            .map(Into::into)
            .ok_or(ApplicationError::NotFound)
    }
}
