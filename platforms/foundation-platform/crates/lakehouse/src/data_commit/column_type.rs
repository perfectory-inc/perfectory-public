//! The Iceberg type of a contract column.

use anyhow::bail;
use iceberg::spec::PrimitiveType;

/// The Iceberg type of a contract column's logical type.
pub(super) fn iceberg_type(logical_type: &str) -> anyhow::Result<PrimitiveType> {
    Ok(match logical_type {
        "string" => PrimitiveType::String,
        "long" => PrimitiveType::Long,
        "int" | "integer" => PrimitiveType::Int,
        "double" => PrimitiveType::Double,
        "boolean" => PrimitiveType::Boolean,
        "date" => PrimitiveType::Date,
        "timestamp" => PrimitiveType::Timestamptz,
        "binary" => PrimitiveType::Binary,
        other => match decimal_type(other) {
            Some((precision, scale)) => PrimitiveType::Decimal { precision, scale },
            None => bail!("no Iceberg type here for the contract type {other}"),
        },
    })
}

/// `decimal(P,S)` of a contract column, as its precision and scale.
fn decimal_type(logical_type: &str) -> Option<(u32, u32)> {
    let (precision, scale) = logical_type
        .strip_prefix("decimal(")?
        .strip_suffix(')')?
        .split_once(',')?;
    Some((precision.trim().parse().ok()?, scale.trim().parse().ok()?))
}
