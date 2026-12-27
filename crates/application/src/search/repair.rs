use crate::ApplicationResult;
use sea_orm::{
    ConnectionTrait, DatabaseTransaction, DbErr, EntityTrait, Order, QueryFilter, QueryOrder,
    QuerySelect,
    sea_query::{Func, NullOrdering, Query},
};
use uuid::Uuid;

/// Serialize repair scans for one job kind. Domain writes still enqueue every change.
pub(crate) async fn repair_targets<E: EntityTrait>(
    transaction: &DatabaseTransaction,
    job_kind: &str,
    payload_key: &str,
    target: E::Column,
    reconciled_at: E::Column,
    row_id: E::Column,
) -> ApplicationResult<Vec<Uuid>> {
    let lock = Func::cust("pg_try_advisory_xact_lock")
        .arg(Func::cust("hashtext").arg("search-repair"))
        .arg(Func::cust("hashtext").arg(job_kind.to_owned()));
    let acquired: bool = transaction
        .query_one(&Query::select().expr_as(lock, "acquired").to_owned())
        .await?
        .ok_or_else(|| DbErr::Custom("missing search repair lock result".into()))?
        .try_get("", "acquired")?;
    if !acquired {
        return Ok(Vec::new());
    }
    // Exclude active work before the limit so stalled workers cannot starve later rows.
    Ok(E::find()
        .select_only()
        .column(target)
        .filter(jobs::without_active_job(job_kind, payload_key, target))
        .order_by_with_nulls(reconciled_at, Order::Asc, NullOrdering::First)
        .order_by_asc(row_id)
        .limit(100)
        .into_tuple::<Uuid>()
        .all(transaction)
        .await?)
}
