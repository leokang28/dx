//! Shared discovery peers describe overlap, not factor correlation or causation.
use super::{error::Result, explanation_inputs::capacity, explanation_request::ExplanationRules};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlapRatio {
    pub numerator: usize,
    pub denominator: usize,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExplanationOverlap {
    pub left_theme_id: String,
    pub right_theme_id: String,
    pub left_peers: usize,
    pub right_peers: usize,
    pub shared_peers: usize,
    pub union_peers: usize,
    pub jaccard: Option<OverlapRatio>,
    pub status: String,
}
pub fn overlaps(
    security: &str,
    discovery: &BTreeMap<String, BTreeSet<String>>,
) -> Result<Vec<ExplanationOverlap>> {
    let rules = ExplanationRules::baseline();
    if discovery.len() > rules.max_themes
        || discovery.values().map(BTreeSet::len).sum::<usize>() > rules.max_discovery_rows
    {
        return Err(capacity("overlap_scope"));
    }
    let peers = discovery
        .iter()
        .map(|(theme, codes)| {
            (
                theme,
                codes
                    .iter()
                    .filter(|c| c.as_str() != security)
                    .collect::<BTreeSet<_>>(),
            )
        })
        .collect::<Vec<_>>();
    let mut rows = Vec::new();
    for (i, (left, a)) in peers.iter().enumerate() {
        for (right, b) in peers.iter().skip(i + 1) {
            let shared = a.intersection(b).count();
            let union = a.len() + b.len() - shared;
            let status = if union < rules.minimum_shared_peers {
                "insufficient_peer_scope"
            } else if shared >= rules.minimum_shared_peers
                && shared * rules.overlap_denominator >= union * rules.overlap_numerator
            {
                "high_overlap"
            } else {
                "low_overlap"
            };
            rows.push(ExplanationOverlap {
                left_theme_id: (*left).clone(),
                right_theme_id: (*right).clone(),
                left_peers: a.len(),
                right_peers: b.len(),
                shared_peers: shared,
                union_peers: union,
                jaccard: (union > 0).then_some(OverlapRatio {
                    numerator: shared,
                    denominator: union,
                }),
                status: status.into(),
            });
        }
    }
    Ok(rows)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn self_excluded_empty_and_exact_overlap_threshold_are_distinct() {
        let own = "000001.SZ";
        let mut inputs = BTreeMap::from([
            ("a".into(), BTreeSet::from([own.into()])),
            ("b".into(), BTreeSet::from([own.into()])),
        ]);
        let r = overlaps(own, &inputs).unwrap();
        assert_eq!(r[0].status, "insufficient_peer_scope");
        assert_eq!(r[0].jaccard, None);
        assert_eq!(r[0].shared_peers, 0);
        inputs
            .get_mut("a")
            .unwrap()
            .extend(["p1", "p2", "p3", "p4"].map(str::to_owned));
        inputs
            .get_mut("b")
            .unwrap()
            .extend(["p1", "p2", "p3", "p5", "p6"].map(str::to_owned));
        let r = overlaps(own, &inputs).unwrap();
        assert_eq!(r[0].status, "high_overlap");
        assert_eq!(
            r[0].jaccard,
            Some(OverlapRatio {
                numerator: 3,
                denominator: 6
            })
        );
        inputs.get_mut("b").unwrap().insert("p7".into());
        assert_eq!(overlaps(own, &inputs).unwrap()[0].status, "low_overlap");
    }
    #[test]
    fn ten_sources_return_all_pairs_and_capacity_is_not_truncated() {
        let mut inputs = (0..10)
            .map(|i| {
                (
                    format!("theme-{i:02}"),
                    ["own", "p1", "p2", "p3"]
                        .map(str::to_owned)
                        .into_iter()
                        .collect(),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let first = overlaps("own", &inputs).unwrap();
        assert_eq!(first.len(), 45);
        assert!(
            first
                .iter()
                .all(|p| p.shared_peers == 3 && p.status == "high_overlap")
        );
        assert_eq!(first, overlaps("own", &inputs).unwrap());
        for i in 10..65 {
            inputs.insert(format!("theme-{i:02}"), BTreeSet::new());
        }
        assert!(overlaps("own", &inputs).is_err());
    }
}
