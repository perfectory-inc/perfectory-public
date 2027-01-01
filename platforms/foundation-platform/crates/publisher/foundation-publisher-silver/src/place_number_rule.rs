//! The numbers places go by: computed of what each was first called, by the one rule of `place-number.contract.json`.

use anyhow::Context as _;
use serde::Deserialize;
use uuid::Uuid;

#[derive(Deserialize)]
struct Rule {
    namespace: Uuid,
    parcel: String,
    legal_dong: String,
    first_map: String,
}

fn rule() -> anyhow::Result<Rule> {
    serde_json::from_str(include_str!(
        "../../../../contracts/lakehouse/place-number.contract.json"
    ))
    .context("place-number.contract.json does not say how a number is computed")
}

/// The map, `YYYYMM`, the chain of parcels begins with.
///
/// # Errors
/// The contract does not parse.
pub fn first_map() -> anyhow::Result<String> {
    Ok(rule()?.first_map)
}

/// The number of the 법정동 whose first code is `code`.
///
/// # Errors
/// The contract does not parse.
pub fn legal_dong(code: &str) -> anyhow::Result<String> {
    let rule = rule()?;
    // A placeholder of the contract's text, not a format argument.
    #[allow(clippy::literal_string_with_formatting_args)]
    let name = rule.legal_dong.replace("{code}", code);
    Ok(Uuid::new_v5(&rule.namespace, name.as_bytes()).to_string())
}

/// `sql` with the rule of a parcel's number in it: `{namespace}` in hex, and `{name}` as an expression of `pnu` and
/// `first_seen`.
#[allow(clippy::literal_string_with_formatting_args)]
pub(crate) fn of_parcels(sql: &str) -> anyhow::Result<String> {
    let rule = rule()?;
    let name = rule
        .parcel
        .replace("{pnu}", "' || pnu || '")
        .replace("{first_seen}", "' || first_seen || '");
    Ok(sql
        .replace("{namespace}", &rule.namespace.simple().to_string())
        .replace("{name}", &format!("'{name}'")))
}
