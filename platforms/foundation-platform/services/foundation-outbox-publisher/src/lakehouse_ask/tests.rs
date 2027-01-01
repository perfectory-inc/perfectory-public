use foundation_serving_files::shape::{FileLine, Name};

use super::has_keys_from;

fn file(first: &str, last: &str) -> FileLine {
    FileLine {
        first_key: first.to_owned(),
        last_key: last.to_owned(),
        name: Name::of(b"", "run"),
        bytes: 0,
        tail_bytes: 0,
        made_of: String::new(),
    }
}

#[test]
fn the_files_of_a_start_are_those_its_keys_may_lie_in() {
    for (first, last, of) in [
        ("35x", "36a", true),
        ("36a", "36b", true),
        ("36z", "41a", true),
        ("35x", "41a", true),
        ("35x", "35z", false),
        ("41a", "41b", false),
    ] {
        assert_eq!(
            has_keys_from(&file(first, last), "36"),
            of,
            "{first}..{last}"
        );
        assert!(has_keys_from(&file(first, last), ""));
    }
}
