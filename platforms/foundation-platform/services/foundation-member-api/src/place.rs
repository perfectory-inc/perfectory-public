//! Where a place is now: two the registry found to be one are read as one (`member.place_redirect`), and the rows that
//! name them stay as they were written.

/// The SQL of where `place`, an expression of a place's id, is now; a column is named with its table.
#[must_use]
pub fn now(place: &str) -> String {
    format!(
        "coalesce((SELECT moved.redirect_to FROM member.place_redirect moved WHERE moved.place_id = {place}), {place})"
    )
}

/// The SQL of whether `column`, named with its table, names the place that `place` does, by whatever number either has.
#[must_use]
pub fn same(column: &str, place: &str) -> String {
    let now = now(place);
    // One array, not an OR of two: the column's index finds it.
    format!(
        "{column} = ANY (ARRAY(SELECT {now} UNION ALL SELECT other.place_id FROM member.place_redirect other \
          WHERE other.redirect_to = {now}))"
    )
}
