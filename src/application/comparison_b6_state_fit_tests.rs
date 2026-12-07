//! Source-namespace fixtures retain original independent proofs; no namespace/time rewrites.
use super::*;
use crate::domain::{
    comparison_cohorts::tests::Case as ModelCase,
    comparison_linear::{
        b6_tests::b6,
        proof_tests::{at_source, attach, no_training, ready},
    },
    comparison_models::comparison_model_schema,
    research_request::ResearchTrack,
};

fn projected(
    c: &Case,
    p: &ComparisonStateProof,
    cases: &[ModelCase],
) -> (
    ComparisonStateFeatures,
    BTreeMap<String, ComparisonSourceReference>,
) {
    let (key, inventory) = reference(p);
    let out = state_features(
        &state_feature_schema(&cases[0].capabilities, &ComparisonRules::baseline()).unwrap(),
        ComparisonStateInput {
            context: &cases[0].context,
            candidate: &c.candidate,
            selected: Some(ComparisonStateSelection {
                proof: p,
                source: &key,
            }),
        },
        &inventory,
        &ComparisonRules::baseline(),
    )
    .unwrap();
    (out, inventory)
}
fn original_hash(c: &Case) -> String {
    content_hash(&(&c.state, &c.reports, &c.receipts, &c.episodes, &c.members)).unwrap()
}

#[test]
fn comparison_b6_proof_states_enter_fit_with_original_pool_one_hot_and_optional_current_members() {
    let c = case(true, true);
    let original = original_hash(&c);
    let proof = verify(&c, None).unwrap();
    assert!(proof.qualification.state_label_qualified);
    for has_members in [true, false] {
        let mut cases = at_source(&context(&c), &c.candidate.observation.members);
        if !has_members {
            let old = &cases[0].capabilities;
            let mut days = old.sources.clone();
            days[0].families.insert(
                ResearchFeatureFamily::ValidatedMembers,
                ResearchCapabilityEvidence::Missing {
                    reason: "synthetic no selected current member feature source".into(),
                },
            );
            let matrix = derive_capabilities(
                days,
                &old.response,
                &old.random_seed,
                &ResearchRules::baseline(),
            )
            .unwrap();
            let schema = comparison_model_schema(&matrix, &ComparisonRules::baseline()).unwrap();
            for row in &mut cases {
                row.cells.retain(|f| f.key != "member_independent_fraction");
                row.capabilities = matrix.clone();
                row.schema = schema.clone();
            }
        }
        let (out, inventory) = projected(&c, &proof, &cases);
        assert_eq!(out.original_observation_members, 1);
        assert!(
            out.cells
                .iter()
                .all(|f| f.coverage.covered == 4 && f.coverage.expected == Some(4))
        );
        for (i, v) in ["0.5", "0.005", "2.5", "0.05"].iter().enumerate() {
            observed(&out, i, v);
        }
        assert_eq!(
            out.cells[4..]
                .iter()
                .filter(
                    |f| matches!(&f.value,ComparisonFeatureValue::Observed{value} if value=="1")
                )
                .count(),
            1
        );
        let audit = out.selected.as_ref().unwrap();
        assert_eq!(audit.original_build, c.state.input.build_fingerprint);
        assert_eq!(audit.snapshot.frame.metrics.len(), 16);
        assert_eq!(audit.qualification.frozen_denominator, 4);
        assert_eq!(
            audit.latest_supplied_receipt,
            proof.latest_supplied_receipt()
        );
        attach(&mut cases, &out.cells, &inventory);
        let model = ready(&cases, &out.cells);
        assert_eq!(
            model.scaler().columns().len(),
            if has_members { 48 } else { 47 }
        );
        assert!(model.original_capability().actual_name.ends_with("states"));
        assert_eq!(
            out.content_hash,
            projected(&c, &proof, &cases).0.content_hash
        );
    }
    assert_eq!(original, original_hash(&c));
}

#[test]
fn comparison_b6_proof_continuous_state_qualification_does_not_fill_unknown_label_columns() {
    let c = case(false, true);
    let original = original_hash(&c);
    let proof = verify(&c, None).unwrap();
    assert!(proof.qualification.fixed_pool_qualified);
    assert!(!proof.qualification.state_label_qualified);
    let mut cases = at_source(&context(&c), &c.candidate.observation.members);
    let (out, inventory) = projected(&c, &proof, &cases);
    for (i, v) in ["0.5", "0.005", "2.5", "0.05"].iter().enumerate() {
        observed(&out, i, v);
    }
    assert!(
        out.cells[4..]
            .iter()
            .all(|f| matches!(f.value, ComparisonFeatureValue::Missing { .. }))
    );
    assert!(out.cells.iter().all(|f| f.coverage.expected == Some(4)));
    attach(&mut cases, &out.cells, &inventory);
    no_training(&cases);
    assert_eq!(
        b6(&cases, ResearchTrack::Detector)
            .unwrap()
            .scaler()
            .columns()
            .len(),
        48
    );
    assert_eq!(original, original_hash(&c));
}

#[test]
fn comparison_b6_proof_current_confirmation_does_not_backfill_absent_historical_pool() {
    let c = case(true, false);
    let proof = verify(&c, None).unwrap();
    assert_eq!(proof.qualification.frozen_denominator, 0);
    let mut cases = at_source(&context(&c), &c.candidate.observation.members);
    let (out, inventory) = projected(&c, &proof, &cases);
    assert!(out.cells.iter().all(
        |f| matches!(f.value, ComparisonFeatureValue::Missing { .. })
            && f.coverage.expected == Some(0)
    ));
    attach(&mut cases, &out.cells, &inventory);
    no_training(&cases);
}

#[test]
fn comparison_b6_proof_missing_original_ancestry_and_later_state_run_stop_before_fit() {
    let mut c = case(true, true);
    let original = original_hash(&c);
    let prior = c.state.request.prior_member_run_id.unwrap();
    let prior_proof = c.proofs.remove(&prior).unwrap();
    assert!(verify(&c, None).is_err());
    c.proofs.insert(prior, prior_proof);
    let record = c.members.remove(&prior).unwrap();
    assert!(verify(&c, None).is_err());
    c.members.insert(prior, record);
    assert_eq!(original, original_hash(&c));
    let later = verify(&c, None).unwrap();
    select_days(&mut c, 0, 2);
    let earlier = verify(&c, None).unwrap();
    let cases = at_source(&context(&c), &c.candidate.observation.members);
    let saved = projected(&c, &earlier, &cases).0.content_hash;
    let (key, inventory) = reference(&later);
    assert!(
        state_features(
            &state_feature_schema(&cases[0].capabilities, &ComparisonRules::baseline()).unwrap(),
            ComparisonStateInput {
                context: &cases[0].context,
                candidate: &c.candidate,
                selected: Some(ComparisonStateSelection {
                    proof: &later,
                    source: &key
                })
            },
            &inventory,
            &ComparisonRules::baseline()
        )
        .is_err()
    );
    assert_eq!(saved, projected(&c, &earlier, &cases).0.content_hash);
}
