//! The industrial complexes' boundaries, in memory, and the one a point lies in.

use std::collections::BTreeMap;

pub mod route;
#[cfg(test)]
mod tests;

/// Every complex with a boundary, by its id.
#[derive(Debug, Default)]
pub struct Complexes(BTreeMap<String, Complex>);

#[derive(Debug)]
struct Complex {
    name: String,
    /// The least and the greatest longitude and latitude of its edges.
    west: f64,
    east: f64,
    south: f64,
    north: f64,
    edges: Vec<[f64; 4]>,
}

impl Complexes {
    /// Adds an edge, its south end first, to the boundary of the complex `id`.
    pub fn add(&mut self, id: &str, name: &str, edge: [f64; 4]) {
        let [x1, y1, x2, y2] = edge;
        let complex = self.0.entry(id.to_owned()).or_insert_with(|| Complex {
            name: name.to_owned(),
            west: f64::INFINITY,
            east: f64::NEG_INFINITY,
            south: f64::INFINITY,
            north: f64::NEG_INFINITY,
            edges: Vec::new(),
        });
        complex.west = complex.west.min(x1).min(x2);
        complex.east = complex.east.max(x1).max(x2);
        complex.south = complex.south.min(y1);
        complex.north = complex.north.max(y2);
        complex.edges.push(edge);
    }

    /// The id and the name of the one complex the point lies in; none when it lies in none or in two.
    #[must_use]
    pub fn around(&self, lon: f64, lat: f64) -> Option<(&str, &str)> {
        let mut inside = self
            .0
            .iter()
            .filter(|(_, complex)| complex.takes_in(lon, lat));
        let (id, complex) = inside.next()?;
        inside
            .next()
            .is_none()
            .then_some((id.as_str(), complex.name.as_str()))
    }
}

impl Complex {
    /// By the even-odd rule: a line east from a point inside crosses the boundary an odd number of times. An edge holds
    /// its south end and not its north, so a point on the line two complexes share is never in both.
    fn takes_in(&self, lon: f64, lat: f64) -> bool {
        (self.west..=self.east).contains(&lon)
            && (self.south..self.north).contains(&lat)
            && self
                .edges
                .iter()
                .filter(|[x1, y1, x2, y2]| {
                    *y1 <= lat && *y2 > lat && x1 + (lat - y1) / (y2 - y1) * (x2 - x1) > lon
                })
                .count()
                % 2
                == 1
    }
}
