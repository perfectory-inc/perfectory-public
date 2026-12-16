//! The one SQL rendering of a listing filter (SSOT item 4).
//!
//! Every listing query that filters (the card list, the marker tiles, masks and count) renders its
//! filter here, against the `listing` table under an alias, with bind parameters only: the
//! catalog's column names are checked identifiers, and every value is a parameter.

use listing_domain::repository::{FilterOp, FilterValue, ListingFilter, RepoError};
use sqlx::postgres::PgArguments;
use sqlx::query::Query;
use sqlx::Postgres;

enum Bind {
    Texts(Vec<String>),
    Number(f64),
    Integer(i64),
    Text(String),
}

/// A rendered filter: a boolean SQL expression and its parameters, in placeholder order.
pub(super) struct FilterPredicate {
    /// The expression (`TRUE` for the empty filter).
    pub sql: String,
    binds: Vec<Bind>,
}

impl FilterPredicate {
    /// Renders `filter` against `alias` (a `listing` row), numbering placeholders from
    /// `first_placeholder`.
    pub(super) fn render(
        filter: &ListingFilter,
        alias: &str,
        first_placeholder: usize,
    ) -> Result<Self, RepoError> {
        let clauses = filter
            .clauses()
            .map_err(|e| RepoError::Database(e.to_string()))?;
        let mut parts = Vec::with_capacity(clauses.len());
        let mut binds = Vec::with_capacity(clauses.len());
        for (offset, clause) in clauses.iter().enumerate() {
            let n = first_placeholder + offset;
            let column = format!("{alias}.{}", clause.column);
            parts.push(match clause.op {
                FilterOp::In => format!("{column} = ANY(${n}::text[])"),
                FilterOp::Gte => format!("{column} >= ${n}"),
                FilterOp::Lte => format!("{column} <= ${n}"),
                FilterOp::Prefix => format!("starts_with({column}, ${n})"),
                FilterOp::Eq => format!("{column} = ${n}"),
            });
            binds.push(match clause.value {
                FilterValue::Texts(values) => Bind::Texts(values.clone()),
                FilterValue::Number(value) => Bind::Number(*value),
                FilterValue::Integer(value) => Bind::Integer(*value),
                FilterValue::Text(value) => Bind::Text(value.clone()),
            });
        }
        let sql = if parts.is_empty() {
            "TRUE".to_owned()
        } else {
            parts.join(" AND ")
        };
        Ok(Self { sql, binds })
    }

    /// Binds the parameters, after whatever `query` already bound.
    pub(super) fn bind<'q>(
        self,
        query: Query<'q, Postgres, PgArguments>,
    ) -> Query<'q, Postgres, PgArguments> {
        self.binds
            .into_iter()
            .fold(query, |query, bind| match bind {
                Bind::Texts(values) => query.bind(values),
                Bind::Number(value) => query.bind(value),
                Bind::Integer(value) => query.bind(value),
                Bind::Text(value) => query.bind(value),
            })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;

    #[test]
    fn every_value_is_a_placeholder() {
        let filter = ListingFilter::from_pairs([
            ("types", "factory,warehouse"),
            ("min_area_m2", "300"),
            ("admin_code", "99999"),
        ])
        .expect("filter");
        let predicate = FilterPredicate::render(&filter, "f", 4).expect("render");
        assert_eq!(
            predicate.sql,
            "starts_with(f.admin_code, $4) AND f.area_m2 >= $5 AND f.listing_type = ANY($6::text[])"
        );
        assert!(!predicate.sql.contains("99999"));
    }

    #[test]
    fn the_empty_filter_is_true() {
        let predicate = FilterPredicate::render(&ListingFilter::default(), "f", 1).expect("render");
        assert_eq!(predicate.sql, "TRUE");
    }
}
