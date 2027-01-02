//! The tile that several archives' tiles make, and what the other tests make and read tiles with.
//! Feature ids are synthetic (`99999…`).

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use super::*;

/// An MVT `Value`, to write test tiles and to read a value whatever bytes wrote it.
#[derive(Clone, PartialEq, prost::Message)]
#[allow(clippy::struct_field_names)] // the names of the MVT specification
struct TestValue {
    #[prost(string, optional, tag = "1")]
    string_value: Option<String>,
    #[prost(float, optional, tag = "2")]
    float_value: Option<f32>,
    #[prost(double, optional, tag = "3")]
    double_value: Option<f64>,
    #[prost(int64, optional, tag = "4")]
    int_value: Option<i64>,
    #[prost(uint64, optional, tag = "5")]
    uint_value: Option<u64>,
    #[prost(sint64, optional, tag = "6")]
    sint_value: Option<i64>,
    #[prost(bool, optional, tag = "7")]
    bool_value: Option<bool>,
}

fn text(value: &str) -> Vec<u8> {
    TestValue {
        string_value: Some(value.to_owned()),
        ..TestValue::default()
    }
    .encode_to_vec()
}

/// One layer whose features each carry `properties` in the layer's own key and value order.
pub fn layer(name: &str, extent: u32, features: &[(u64, &[(&str, &str)])]) -> Layer {
    let mut layer = Layer {
        name: name.to_owned(),
        extent: Some(extent),
        version: Some(2),
        ..Layer::default()
    };
    for (id, properties) in features {
        let mut tags = Vec::new();
        for (key, value) in *properties {
            let key_at = layer
                .keys
                .iter()
                .position(|known| known == key)
                .unwrap_or_else(|| {
                    layer.keys.push((*key).to_owned());
                    layer.keys.len() - 1
                });
            let value = text(value);
            let value_at = layer
                .values
                .iter()
                .position(|known| *known == value)
                .unwrap_or_else(|| {
                    layer.values.push(value);
                    layer.values.len() - 1
                });
            tags.extend([key_at, value_at].map(|at| u32::try_from(at).unwrap()));
        }
        layer.features.push(Feature {
            id: Some(*id),
            tags,
            kind: Some(3),
            // Not a real command stream: the merge moves a geometry and never reads it.
            geometry: vec![9, (*id % 251) as u8, 7, 15],
        });
    }
    layer
}

/// A tile of these layers, as it is before it is stored.
pub fn mvt(layers: Vec<Layer>) -> Vec<u8> {
    Tile { layers }.encode_to_vec()
}

/// What identifies a feature whatever tables its layer keeps: its layer (with extent and
/// version), id, type, geometry bytes, and properties as key and typed value, in key order.
pub type Described = (
    String,
    Option<u32>,
    Option<u32>,
    Option<u64>,
    Option<i32>,
    Vec<u8>,
    Vec<(String, String)>,
);

/// The features of a stored tile, each with how many times the tile holds it.
pub fn features(stored: &[u8]) -> BTreeMap<Described, usize> {
    let tile = Tile::decode(gunzip(stored).unwrap().as_slice()).unwrap();
    let mut found = BTreeMap::new();
    for layer in tile.layers {
        for feature in &layer.features {
            let mut properties: Vec<(String, String)> = feature
                .tags
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    let value = TestValue::decode(layer.values[pair[1] as usize].as_slice());
                    (
                        layer.keys[pair[0] as usize].clone(),
                        format!("{:?}", value.unwrap()),
                    )
                })
                .collect();
            properties.sort();
            *found
                .entry((
                    layer.name.clone(),
                    layer.extent,
                    layer.version,
                    feature.id,
                    feature.kind,
                    feature.geometry.clone(),
                    properties,
                ))
                .or_insert(0) += 1;
        }
    }
    found
}

/// Two archives' tiles of one place, which keep their keys and values in different orders and share some of them.
fn two() -> [Vec<u8>; 2] {
    let first: [(u64, &[(&str, &str)]); 2] = [
        (1, &[("pnu", "9999900000000000001"), ("jimok", "dae")]),
        (2, &[("pnu", "9999900000000000002"), ("jimok", "jeon")]),
    ];
    let second: &[(&str, &str)] = &[
        ("jimok", "dae"),
        ("note", "n1"),
        ("pnu", "9999900000000000003"),
    ];
    let roads = layer("roads", 4096, &[(9, &[("name", "r")])]);
    [
        mvt(vec![layer("parcels", 4096, &first)]),
        mvt(vec![layer("parcels", 4096, &[(3, second)]), roads]),
    ]
}

#[test]
fn the_tile_of_two_has_every_feature_of_both() {
    let parts = two();
    let merged = merge_tiles(&parts).unwrap();
    let mut expected = features(&gzip(&parts[0]).unwrap());
    expected.extend(features(&gzip(&parts[1]).unwrap()));
    assert_eq!(expected.len(), 4);
    assert_eq!(features(&gzip(&merged).unwrap()), expected);
    // One layer a name, the first archive's first.
    let layers = Tile::decode(merged.as_slice()).unwrap().layers;
    let names: Vec<&str> = layers.iter().map(|layer| layer.name.as_str()).collect();
    assert_eq!(names, ["parcels", "roads"]);
}

#[test]
fn two_that_disagree_on_a_layer_make_none() {
    let tile = |extent| {
        let land: &[(&str, &str)] = &[("pnu", "9999900000000000001")];
        mvt(vec![layer("parcels", extent, &[(1, land)])])
    };
    let refused = merge_tiles(&[tile(4096), tile(8192)]).unwrap_err();
    assert!(
        format!("{refused:#}").contains("not baked alike"),
        "{refused:#}"
    );
}
