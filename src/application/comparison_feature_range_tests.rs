//! Fixed synthetic source IDs: interleaving must not depend on random database UUIDs.
use super::*;
use crate::domain::comparison_features::{
    ComparisonFeatureCell, ComparisonFeatureCoverage, ComparisonFeatureValue,
};

fn input(id: char, day: usize) -> ComparisonFeatureInput {
    ComparisonFeatureInput {
        sample_id: id.to_string().repeat(64),
        cells: vec![ComparisonFeatureCell {
            key: "synthetic_order_binding".into(),
            value: ComparisonFeatureValue::Missing {
                reason: format!("synthetic_day_{day}_candidate_{id}"),
            },
            coverage: ComparisonFeatureCoverage {
                covered: 0,
                expected: Some(day + 1),
            },
            sources: vec![],
        }],
    }
}

#[test]
fn comparison_range_fixed_original_pages_interleave_complete_day_inputs() {
    let first = [input('a', 0), input('c', 0), input('e', 0)];
    let second = [input('b', 1), input('d', 1), input('f', 1)];
    let daily: Vec<_> = first.into_iter().chain(second).collect();
    let expected = [
        input('a', 0),
        input('b', 1),
        input('c', 0),
        input('d', 1),
        input('e', 0),
        input('f', 1),
    ];
    assert_ne!(
        serde_json::to_vec(&daily).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
    let mut pending = daily
        .into_iter()
        .map(|v| (v.sample_id.clone(), v))
        .collect();
    for page in expected.chunks(3) {
        let actual =
            take_original_inputs(&mut pending, page.iter().map(|v| v.sample_id.as_str())).unwrap();
        assert_eq!(
            serde_json::to_vec(&actual).unwrap(),
            serde_json::to_vec(page).unwrap()
        );
    }
    assert!(pending.is_empty());
}

#[test]
fn comparison_range_missing_or_repeated_original_id_returns_no_partial_page() {
    for invalid in ['a', 'f'] {
        let mut pending = [('a', 0), ('b', 1)]
            .into_iter()
            .map(|(id, day)| input(id, day))
            .map(|v| (v.sample_id.clone(), v))
            .collect();
        let ids = ['a', invalid].map(|id| id.to_string().repeat(64));
        assert_eq!(
            take_original_inputs(&mut pending, ids.iter().map(String::as_str))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        // A failed page has consumed part of the private working state. The
        // enclosing repository discards it, and never publishes a partial range.
        assert!(!pending.contains_key(&"a".repeat(64)));
        assert!(pending.contains_key(&"b".repeat(64)));
    }
}
