use crate::organizations::OrganizationService;
use sea_orm::DatabaseConnection;

#[derive(Clone)]
pub struct ApiAccessService {
    pub(super) database: DatabaseConnection,
    pub(super) organizations: OrganizationService,
}
impl ApiAccessService {
    pub fn new(database: DatabaseConnection, organizations: OrganizationService) -> Self {
        Self {
            database,
            organizations,
        }
    }
}
