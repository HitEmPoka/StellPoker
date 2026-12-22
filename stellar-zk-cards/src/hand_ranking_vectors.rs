//! Golden hand-ranking vectors (Issue #989).
//!
//! The vectors live in `fixtures/hand-ranking/v1/vectors.json` and are shared
//! with the Noir circuit tests (`circuits/lib/src/hand_ranking_vectors.nr`)
//! and the TypeScript frontend tests (`app/src/__tests__/hand-ranking-vectors.test.ts`).
//! Any divergence in category, tiebreak or ordering fails the build.
use crate::{evaluate_hand, HandCategory};
use serde::Deserialize;
use std::collections::HashMap;
use std::string::String;
use std::vec::Vec;

#[derive(Debug, Deserialize)]
struct Vector {
    id: String,
    hand: [u32; 7],
    category: u32,
    category_name: String,
    tiebreak: [u32; 5],
}
#[derive(Debug, Deserialize)]
struct Comparison {
    id: String,
    a: String,
    b: String,
    ordering: i32,
}
#[derive(Debug, Deserialize)]
struct File {
    schema: String,
    version: u32,
    vectors: Vec<Vector>,
    comparisons: Vec<Comparison>,
}

fn load() -> File {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../fixtures/hand-ranking/v1/vectors.json");
    let raw = std::fs::read_to_string(path).expect("read vectors");
    serde_json::from_str(&raw).expect("parse vectors")
}

fn category_name(category: u32) -> &'static str {
    match category {
        0 => "HighCard",
        1 => "OnePair",
        2 => "TwoPair",
        3 => "ThreeOfAKind",
        4 => "Straight",
        5 => "Flush",
        6 => "FullHouse",
        7 => "FourOfAKind",
        8 => "StraightFlush",
        9 => "RoyalFlush",
        _ => "Unknown",
    }
}

#[test]
fn vectors_schema() {
    let f = load();
    assert_eq!(f.schema, "stellpoker.hand-ranking-vectors/v1");
    assert_eq!(f.version, 1);
    assert!(!f.vectors.is_empty());
}

#[test]
fn vectors_match_rust_evaluator() {
    let f = load();
    let mut by = HashMap::new();
    for v in &f.vectors {
        let r = evaluate_hand(&v.hand);
        assert_eq!(r.category(), v.category, "{}: category", v.id);
        assert_eq!(
            category_name(r.category()),
            v.category_name,
            "{}: category_name",
            v.id
        );
        assert_eq!(r.canonical_tiebreak(), v.tiebreak, "{}: tiebreak", v.id);
        by.insert(v.id.clone(), r);
    }
    for c in &f.comparisons {
        let a = by.get(&c.a).expect("a");
        let b = by.get(&c.b).expect("b");
        let actual = if a.beats(b) {
            1
        } else if b.beats(a) {
            -1
        } else {
            0
        };
        assert_eq!(actual, c.ordering, "{}", c.id);
    }
}

#[test]
fn vectors_cover_all_categories_wheels_and_kicker_ties() {
    let f = load();
    let mut categories: Vec<u32> = f.vectors.iter().map(|v| v.category).collect();
    categories.sort_unstable();
    categories.dedup();
    assert_eq!(
        categories,
        (0..=9).collect::<Vec<_>>(),
        "all 10 categories must be covered"
    );
    assert!(
        f.vectors.iter().any(|v| v.id.contains("wheel")),
        "wheel vectors required"
    );
    assert!(
        f.vectors.iter().any(|v| v.id.contains("kicker")),
        "kicker tie vectors required"
    );
    assert!(
        f.vectors.iter().any(|v| v.id.contains("tie")),
        "tie vectors required"
    );
}

#[test]
fn category_enum_matches_vector_names() {
    assert_eq!(category_name(HandCategory::HighCard as u32), "HighCard");
    assert_eq!(category_name(HandCategory::OnePair as u32), "OnePair");
    assert_eq!(category_name(HandCategory::TwoPair as u32), "TwoPair");
    assert_eq!(
        category_name(HandCategory::ThreeOfAKind as u32),
        "ThreeOfAKind"
    );
    assert_eq!(category_name(HandCategory::Straight as u32), "Straight");
    assert_eq!(category_name(HandCategory::Flush as u32), "Flush");
    assert_eq!(category_name(HandCategory::FullHouse as u32), "FullHouse");
    assert_eq!(
        category_name(HandCategory::FourOfAKind as u32),
        "FourOfAKind"
    );
    assert_eq!(
        category_name(HandCategory::StraightFlush as u32),
        "StraightFlush"
    );
    assert_eq!(category_name(HandCategory::RoyalFlush as u32), "RoyalFlush");
}
