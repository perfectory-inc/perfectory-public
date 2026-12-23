//! How the 건축인허가 document writes a field.

/// The version of the rows this module shapes: raise it in the change that changes a row here.
pub const CODE_VERSION: &str = "1";

/// A field as the document writes it: trimmed, an empty one null.
pub(crate) fn text(field: &str) -> String {
    format!("CASE WHEN trim({field}, ' ') = '' THEN NULL ELSE trim({field}, ' ') END")
}
