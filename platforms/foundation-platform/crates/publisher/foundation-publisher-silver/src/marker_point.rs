//! Where a shape's marker stands on the map: one definition for every reader.

/// Defines `marker_point(shape)`: the centre of the largest circle inside the shape (the pole of
/// inaccessibility, polylabel's rule), NULL for an empty one.
///
/// The centroid of an L-shaped, curved or ringed parcel can lie outside it, on the neighbour's land:
/// it did for 137 of 2,720 parcels of one map tile (2026-12-22). The connection holds the `spatial`
/// extension; the circle's tolerance is its default, a thousandth of the shape's larger side.
pub const MARKER_POINT_MACRO: &str = "CREATE OR REPLACE TEMP MACRO marker_point(shape) AS \
    CASE WHEN ST_IsEmpty(shape) THEN NULL ELSE ST_MaximumInscribedCircle(shape).center END;";

#[cfg(test)]
mod tests {
    use duckdb::Connection;

    use super::MARKER_POINT_MACRO;

    /// Whether the marker point and the centroid of `shape` lie inside it.
    fn inside(shape: &str) -> anyhow::Result<(bool, bool)> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch("INSTALL spatial; LOAD spatial;")?;
        connection.execute_batch(MARKER_POINT_MACRO)?;
        Ok(connection.query_row(
            &format!(
                "SELECT ST_Within(marker_point(g), g), ST_Within(ST_Centroid(g), g) \
                 FROM (SELECT ST_GeomFromText('{shape}') AS g)"
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    }

    #[test]
    fn a_marker_stands_inside_a_shape_its_centroid_lies_outside_of() -> anyhow::Result<()> {
        // An L, then a square ring around a hole.
        for shape in [
            "POLYGON((0 0, 10 0, 10 1, 1 1, 1 10, 0 10, 0 0))",
            "POLYGON((0 0, 10 0, 10 10, 0 10, 0 0), (1 1, 1 9, 9 9, 9 1, 1 1))",
        ] {
            assert_eq!(inside(shape)?, (true, false), "{shape}");
        }
        Ok(())
    }

    #[test]
    fn an_empty_shape_has_no_marker_and_fails_no_read() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch("INSTALL spatial; LOAD spatial;")?;
        connection.execute_batch(MARKER_POINT_MACRO)?;
        let none: bool = connection.query_row(
            "SELECT marker_point(g) IS NULL FROM (SELECT ST_GeomFromText('POLYGON EMPTY') AS g)",
            [],
            |row| row.get(0),
        )?;
        assert!(none);
        Ok(())
    }
}
