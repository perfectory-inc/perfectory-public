use super::Complexes;

/// A ring's edges, each from its south end to its north; one along a parallel is none.
fn edges(ring: &[(f64, f64)]) -> impl Iterator<Item = [f64; 4]> + '_ {
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .filter(|(from, to)| (from.1 - to.1).abs() > 0.0)
        .map(|(from, to)| {
            let (south, north) = if from.1 < to.1 {
                (from, to)
            } else {
                (to, from)
            };
            [south.0, south.1, north.0, north.1]
        })
}

fn square(west: f64, south: f64, side: f64) -> [(f64, f64); 4] {
    let (east, north) = (west + side, south + side);
    [(west, south), (east, south), (east, north), (west, north)]
}

/// `a` with a hole in it, `b` beside it, and `c` over a corner of `b`.
fn complexes() -> Complexes {
    let mut complexes = Complexes::default();
    for (id, name, rings) in [
        (
            "a",
            "가상일반산업단지",
            vec![square(0.0, 0.0, 10.0), square(4.0, 4.0, 2.0)],
        ),
        ("b", "가상국가산업단지", vec![square(10.0, 0.0, 10.0)]),
        ("c", "가상농공단지", vec![square(18.0, 8.0, 10.0)]),
    ] {
        for edge in rings.iter().flat_map(|ring| edges(ring)) {
            complexes.add(id, name, edge);
        }
    }
    complexes
}

#[test]
fn a_point_is_in_the_one_complex_around_it() {
    let complexes = complexes();
    for (why, point, around) in [
        ("inside a", (1.0, 1.0), Some(("a", "가상일반산업단지"))),
        ("in a's hole", (5.0, 5.0), None),
        (
            "east of a's hole",
            (7.0, 5.0),
            Some(("a", "가상일반산업단지")),
        ),
        ("inside b", (15.0, 5.0), Some(("b", "가상국가산업단지"))),
        ("in b and c", (19.0, 9.0), None),
        ("in c alone", (25.0, 15.0), Some(("c", "가상농공단지"))),
        ("west of all", (-1.0, 5.0), None),
        ("east of all", (40.0, 5.0), None),
        ("south of all", (5.0, -1.0), None),
        ("north of all", (5.0, 40.0), None),
    ] {
        assert_eq!(complexes.around(point.0, point.1), around, "{why}");
    }
}

#[test]
fn a_point_on_the_line_two_share_is_in_one() {
    assert_eq!(complexes().around(10.0, 5.0).map(|(id, _)| id), Some("b"));
}
