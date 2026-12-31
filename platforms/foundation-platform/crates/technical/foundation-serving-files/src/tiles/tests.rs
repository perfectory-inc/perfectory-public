//! Which file a tile lies in.

#![allow(clippy::unwrap_used)]

use pmtiles::{TileCoord, TileId};

use super::{key_of, square_of};

fn tile(zoom: u8, x: u32, y: u32) -> TileId {
    TileCoord::new(zoom, x, y).unwrap().into()
}

#[test]
fn a_tiles_key_begins_with_the_key_of_every_square_it_lies_in() {
    assert_eq!(key_of(tile(0, 0, 0)), "");
    // The four quarters of the world in the order an archive has them.
    let quarters = [(0, 0), (0, 1), (1, 1), (1, 0)].map(|(x, y)| key_of(tile(1, x, y)));
    assert_eq!(quarters, ["0", "1", "2", "3"]);
    // A place in Korea at the deepest zoom of the parcels, and one at the end of the world.
    for (x, y) in [(111_840, 50_736), (131_071, 131_071)] {
        let key = key_of(tile(17, x, y));
        assert_eq!(key.len(), 17);
        for zoom in 0..=17 {
            let up = 17 - zoom;
            let square = tile(zoom, x >> up, y >> up);
            assert_eq!(key_of(square), key[..usize::from(zoom)], "zoom {zoom}");
            let (found, _) = square_of(tile(17, x, y).value(), usize::from(zoom)).unwrap();
            assert_eq!(found, square, "zoom {zoom}");
        }
    }
}

#[test]
fn of_one_zoom_a_squares_tiles_are_one_row_of_numbers() {
    let (x, y) = (873, 396);
    let square = tile(10, x, y);
    let mut numbers: Vec<u64> = (0..16)
        .map(|at| tile(12, x * 4 + at % 4, y * 4 + at / 4).value())
        .collect();
    numbers.sort_unstable();
    let (found, its) = square_of(numbers[7], 10).unwrap();
    assert_eq!(found, square);
    assert_eq!(numbers, its.collect::<Vec<_>>());
    assert!(
        square_of(tile(9, 0, 0).value(), 10).is_err(),
        "a tile of a lower zoom lies in several"
    );
}
