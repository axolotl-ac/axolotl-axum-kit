use super::fcm::{FcmClient, FcmSettings};
use crate::{ApplicationResult, authorization::Authorization, config::SecretKeys};
use sea_orm::DatabaseConnection;
use std::sync::Arc;

#[derive(Clone)]
pub struct NotificationService {
    pub(super) database: DatabaseConnection,
    pub(super) authorization: Arc<Authorization>,
    pub(super) secret_keys: SecretKeys,
    pub(super) fcm: Option<Arc<FcmClient>>,
}
impl NotificationService {
    pub fn new(
        database: DatabaseConnection,
        authorization: Arc<Authorization>,
        secret_keys: SecretKeys,
        settings: Option<FcmSettings>,
    ) -> ApplicationResult<Self> {
        Ok(Self {
            database,
            authorization,
            secret_keys,
            fcm: settings.map(FcmClient::new).transpose()?.map(Arc::new),
        })
    }
}
