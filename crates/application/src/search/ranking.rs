use super::index::SearchCandidate;
use sea_orm::ExprTrait;
use std::collections::HashMap;
use uuid::Uuid;

/// Use the index only for order. Return each authorized database row at most once.
pub(crate) fn in_search_order<T>(
    rows: Vec<T>,
    candidates: impl IntoIterator<Item = Uuid>,
    id: impl Fn(&T) -> Uuid,
) -> Vec<T> {
    let mut authorized: HashMap<_, _> = rows.into_iter().map(|row| (id(&row), row)).collect();
    candidates
        .into_iter()
        .filter_map(|id| authorized.remove(&id))
        .collect()
}

pub(crate) fn versioned_candidates(
    hits: &[SearchCandidate],
    id: impl sea_orm::sea_query::IntoColumnRef + Clone,
    version: impl sea_orm::sea_query::IntoColumnRef + Clone,
) -> sea_orm::Condition {
    use sea_orm::sea_query::Expr;
    let mut condition = sea_orm::Condition::any().add(Expr::val(false));
    for hit in hits {
        if let Some(revision) = hit.version {
            condition = condition.add(
                sea_orm::Condition::all()
                    .add(Expr::col(id.clone()).eq(hit.id))
                    .add(Expr::col(version.clone()).eq(revision)),
            );
        }
    }
    condition
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranking_excludes_unknown_duplicate_and_missing_candidates() {
        let first = Uuid::now_v7();
        let second = Uuid::now_v7();
        let rows = vec![
            (second, "two"),
            (Uuid::now_v7(), "unranked"),
            (first, "one"),
        ];
        let ordered = in_search_order(rows, [Uuid::now_v7(), first, first, second], |row| row.0);
        assert_eq!(ordered, [(first, "one"), (second, "two")]);
    }
}
