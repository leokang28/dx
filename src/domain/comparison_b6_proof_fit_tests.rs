//! Original source producers enter the qualified learner at their own time/namespace.
//! Other families are explicit synthetic numeric controls; full cross-source assembly is task 3.4.
use super::b6_tests::b6;
use super::tests::successful;
use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case_with_input},
    comparison_features::{
        ComparisonFeatureCell, ComparisonFeatureContext, ComparisonFeatureValue,
    },
    comparison_link_features::{link_features, tests as links},
    comparison_member_features::{
        ComparisonMemberInput, ComparisonMemberSelection, member_feature_schema, member_features,
        tests as members,
    },
    comparison_scaling::tests::{identify, row, value},
    outcome_input_tests::fixture_with_plan,
    outcome_plan::{OutcomePlan, tests::fixture as plan_fixture},
    outcome_rules::OutcomeRules,
    research_capabilities::{
        ResearchCapabilityEvidence, ResearchFeatureFamily, derive_capabilities,
    },
    research_member_independence::tests::{inputs, predecessor},
    research_request::{ResearchPartition, ResearchPartitions, ResearchTrack},
    research_rules::ResearchRules,
    theme_business::BusinessProjectionStatus,
    theme_evidence::LinkKind,
    theme_result::ThemeObservation,
};
use chrono::{Datelike, Duration, Weekday};
use uuid::Uuid;

pub(crate) type Inventory = BTreeMap<String, ComparisonSourceReference>;
pub(crate) fn at_source(context: &ComparisonFeatureContext, securities: &[String]) -> Vec<Case> {
    let (mut candidate, mut calendar, mut closes) = plan_fixture();
    candidate.trigger_at = context.trigger_at;
    candidate.session_date = context
        .trigger_at
        .with_timezone(&chrono_tz::Asia::Shanghai)
        .date_naive();
    candidate.mode = context.mode;
    candidate.provenance = context.provenance;
    candidate.securities = securities.to_vec();
    calendar.from = candidate.session_date - Duration::days(1);
    calendar.to = candidate.session_date + Duration::days(31);
    calendar.observed_at = context.trigger_at;
    calendar.days = (0..(calendar.to - calendar.from).num_days())
        .map(|n| {
            let d = calendar.from + Duration::days(n);
            (d, !matches!(d.weekday(), Weekday::Sat | Weekday::Sun))
        })
        .collect();
    calendar.source_content_hash = content_hash(&calendar.days).unwrap();
    closes[0].session_date = candidate.session_date;
    // A 15:00 trigger cannot have a final daily close received at 14:30.
    closes[0].times.ingested_at = context.trigger_at;
    let plan = OutcomePlan::new(candidate, calendar, closes, &OutcomeRules::baseline()).unwrap();
    let partition = |start, end| ResearchPartition {
        start: context.trigger_at + Duration::days(start),
        end: context.trigger_at + Duration::days(end),
        label_read_as_of: context.trigger_at + Duration::days(end),
    };
    let template = case_with_input(
        &[],
        fixture_with_plan(plan),
        ResearchPartitions {
            train: partition(-1, 4),
            tune: partition(4, 8),
            calibration: partition(8, 12),
            test: partition(12, 16),
        },
    );
    assert_eq!(&template.context, context);
    assert_eq!(
        template.label.as_ref().unwrap().denominator,
        Some(securities.len())
    );
    assert!(!template.capabilities.research_eligible);
    (0..32)
        .map(|i| {
            let mut c = template.clone();
            identify(&mut c, i);
            value(&mut c, 0, if i % 2 == 1 { "1" } else { "0" });
            c
        })
        .collect()
}
pub(crate) fn attach(cases: &mut [Case], cells: &[ComparisonFeatureCell], inventory: &Inventory) {
    for c in cases {
        for cell in cells {
            let i = c.cells.iter().position(|f| f.key == cell.key).unwrap();
            c.cells[i] = cell.clone();
        }
        c.sources.extend(inventory.clone());
    }
}
pub(crate) fn no_training(cases: &[Case]) {
    let model = b6(cases, ResearchTrack::Detector).unwrap();
    assert_eq!(model.registered_samples, cases.len());
    assert_eq!(model.training().used_samples, 0);
    assert!(
        model
            .training()
            .exclusions
            .contains(&ComparisonTrainingExclusion::NoTrainingData)
    );
    assert!(
        !model
            .training()
            .exclusions
            .contains(&ComparisonTrainingExclusion::Unsupported)
    );
    assert!(model.candidates().iter().all(|c| c.solution.is_none()));
    assert!(
        model
            .predict(
                &cases[0].schema,
                row(&cases[0]),
                &cases[0].sources,
                &ComparisonRules::baseline()
            )
            .unwrap()
            .scores
            .iter()
            .all(|s| s.value.is_none())
    );
}
pub(crate) fn ready(cases: &[Case], cells: &[ComparisonFeatureCell]) -> ComparisonLinearCandidates {
    let model = b6(cases, ResearchTrack::Detector).unwrap();
    successful(&model);
    assert_eq!(model.training().used_samples, 32);
    assert_eq!(model.training().combined_groups, 3); // Explicit synthetic dependency design, not real independent groups.
    assert_eq!(
        model.original_capability(),
        &cases[0].capabilities.baselines[&ResearchBaseline::B6]
    );
    for cell in cells {
        let definition = cases[0]
            .schema
            .definitions()
            .iter()
            .find(|d| d.key == cell.key)
            .unwrap();
        let expected = cell
            .encoded_value(definition)
            .unwrap()
            .unwrap()
            .normalize()
            .to_string();
        let bounds = model
            .scaler()
            .columns()
            .iter()
            .find(|c| c.key == cell.key)
            .unwrap()
            .bounds
            .as_ref()
            .unwrap();
        assert_eq!(bounds.minimum, expected);
        assert_eq!(bounds.maximum, expected);
        assert!(bounds.constant);
    }
    assert_eq!(model, b6(cases, ResearchTrack::Detector).unwrap());
    let mut unknown = cases[0].clone();
    unknown.unknown();
    identify(&mut unknown, 100);
    let p = model
        .predict(
            &unknown.schema,
            row(&unknown),
            &unknown.sources,
            &ComparisonRules::baseline(),
        )
        .unwrap();
    assert!(p.in_sample && !p.label_use_eligible);
    assert!(p.scores.iter().all(|s| s.value.is_some()));
    model
}
fn partial_members(cases: &mut [Case]) {
    let old = &cases[0].capabilities;
    let mut days = old.sources.clone();
    let mut later = days[0].clone();
    later.as_of += Duration::days(1);
    later.source_day_hash = content_hash(&"synthetic member capability later day").unwrap();
    days[0].families.insert(
        ResearchFeatureFamily::ValidatedMembers,
        ResearchCapabilityEvidence::Missing {
            reason: "synthetic original bootstrap has no independent members".into(),
        },
    );
    days.push(later);
    let matrix = derive_capabilities(
        days,
        &old.response,
        &old.random_seed,
        &ResearchRules::baseline(),
    )
    .unwrap();
    let schema = comparison_model_schema(&matrix, &ComparisonRules::baseline()).unwrap();
    for c in cases {
        c.capabilities = matrix.clone();
        c.schema = schema.clone();
    }
}
fn member_output(
    c: &members::Case,
    proof: &crate::domain::comparison_member_features::ComparisonMemberProof,
    cases: &[Case],
) -> (
    crate::domain::comparison_member_features::ComparisonMemberFeatures,
    Inventory,
) {
    let (key, inventory) = members::reference(c, proof);
    let out = member_features(
        &member_feature_schema(&cases[0].capabilities, &ComparisonRules::baseline()).unwrap(),
        ComparisonMemberInput {
            context: &cases[0].context,
            observation: &members::observation(c),
            selected: Some(ComparisonMemberSelection {
                run: &c.run,
                proof,
                source: &key,
            }),
        },
        &inventory,
        &ComparisonRules::baseline(),
    )
    .unwrap();
    (out, inventory)
}

#[test]
fn comparison_b6_proof_original_links_retain_conflicts_and_all_type_denominators_through_fit() {
    let (input, inventory) = links::fixture();
    let original = content_hash(&input).unwrap();
    let out = link_features(&input, &inventory, &ComparisonRules::baseline()).unwrap();
    let mut cases = at_source(&input.context, &input.observation.members);
    assert_eq!(
        out.cells
            .iter()
            .map(|c| match &c.value {
                ComparisonFeatureValue::Observed { value } => value.as_str(),
                _ => panic!("complete links"),
            })
            .collect::<Vec<_>>(),
        ["4", "5", "2", "0.75", "0.25", "0.25", "0.25", "0.6", "0.5"]
    );
    assert_eq!(out.types[0].polarities.conflict, 1);
    assert_eq!(out.types[0].polarities.uncertain, 1);
    attach(&mut cases, &out.cells, &inventory);
    ready(&cases, &out.cells);
    assert_eq!(original, content_hash(&input).unwrap());
    assert_eq!(
        out.content_hash,
        link_features(&input, &inventory, &ComparisonRules::baseline())
            .unwrap()
            .content_hash
    );
}

#[test]
fn comparison_b6_proof_unknown_business_blocks_fit_but_complete_zero_is_usable() {
    let (mut input, mut inventory) = links::fixture();
    let w = input.window.as_mut().unwrap();
    w.links
        .retain(|l| l.evidence.link_kind != LinkKind::FundamentalLink);
    w.observations
        .retain(|o| !matches!(o.content, ThemeObservation::Business { .. }));
    w.run.dataset_id = None;
    w.observed_business_links = None;
    let b = &mut w.run.summary.as_mut().unwrap().business;
    b.status = BusinessProjectionStatus::Unavailable;
    b.dataset_hash = None;
    b.provenance = None;
    b.limitations.push("no_business_source_dataset".into());
    links::seal(&mut input, &mut inventory);
    let mut cases = at_source(&input.context, &input.observation.members);
    let out = link_features(&input, &inventory, &ComparisonRules::baseline()).unwrap();
    assert!(out.types[2].coverage.expected.is_none());
    attach(&mut cases, &out.cells, &inventory);
    no_training(&cases);
    let w = input.window.as_mut().unwrap();
    w.run.dataset_id = Some(Uuid::from_u128(4));
    w.observed_business_links = Some(0);
    let b = &mut w.run.summary.as_mut().unwrap().business;
    b.status = BusinessProjectionStatus::Complete;
    b.dataset_hash = Some(content_hash(&"synthetic empty dataset").unwrap());
    b.provenance = Some(input.context.provenance);
    links::seal(&mut input, &mut inventory);
    let out = link_features(&input, &inventory, &ComparisonRules::baseline()).unwrap();
    assert!(matches!(
        out.cells[2].value,
        ComparisonFeatureValue::KnownAbsence { .. }
    ));
    assert!(matches!(
        out.cells[8].value,
        ComparisonFeatureValue::KnownAbsence { .. }
    ));
    attach(&mut cases, &out.cells, &inventory);
    ready(&cases, &out.cells);
}

#[test]
fn comparison_b6_proof_actual_member_pool_fits_but_partial_independence_keeps_unknown_denominator()
{
    for partial in [false, true] {
        let body = if partial {
            "000001.SZ签订订单。000002.SZ拟签订订单。000003.SZ拟签订订单。000004.SZ拟签订订单。"
        } else {
            "000001.SZ签订订单。000002.SZ签订订单。000003.SZ签订订单。000004.SZ签订订单。"
        };
        let c = members::case(1100, body, "2026-11-17", "2026-11-30", None);
        let original = content_hash(&(&c.run, &c.prepared.rows, &c.prepared.output)).unwrap();
        let proof = members::verify(&c, None).unwrap();
        let mut cases = at_source(&members::context(&c), &members::observation(&c).members);
        let (out, inventory) = member_output(&c, &proof, &cases);
        assert_eq!(out.original_observation_members, 1);
        assert_eq!(out.counts.original_pool, 4);
        assert_eq!(out.coverage.expected, Some(4));
        attach(&mut cases, &out.cells, &inventory);
        if partial {
            assert_eq!(
                (out.counts.independently_confirmed, out.counts.unknown),
                (1, 3)
            );
            assert_eq!(out.coverage.covered, 1);
            no_training(&cases);
        } else {
            assert_eq!(out.counts.independently_confirmed, 4);
            assert_eq!(out.coverage.covered, 4);
            ready(&cases, &out.cells);
        }
        assert_eq!(
            original,
            content_hash(&(&c.run, &c.prepared.rows, &c.prepared.output)).unwrap()
        );
    }
}

#[test]
fn comparison_b6_proof_bootstrap_ancestry_is_required_but_never_grants_independent_fit() {
    const MENTIONS: &str = "000001.SZ、000002.SZ、000003.SZ、000004.SZ今日股价波动。";
    let first = members::case(1200, MENTIONS, "2026-11-17", "2026-12-15", None);
    let proof = members::verify(&first, None).unwrap();
    let next = members::case(
        1300,
        MENTIONS,
        "2026-12-16",
        "2027-01-13",
        Some(predecessor(first.run.id, &first.f, &first.prepared)),
    );
    assert!(members::verify(&next, None).is_err());
    let next_proof = members::verify(&next, Some(&proof)).unwrap();
    for (c, p) in [(&first, &proof), (&next, &next_proof)] {
        let mut cases = at_source(&members::context(c), &members::observation(c).members);
        partial_members(&mut cases);
        let (out, inventory) = member_output(c, p, &cases);
        assert_eq!(out.counts.unknown, 4);
        assert_eq!(out.counts.independently_confirmed, 0);
        assert_eq!(out.coverage.expected, Some(4));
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
    }
}

#[test]
fn comparison_b6_proof_independently_failed_pool_is_known_zero_but_cancelled_control_is_unknown() {
    use crate::domain::member_null::MemberStop;
    use crate::domain::state_numeric as n;
    const FACTS: &str =
        "000001.SZ签订订单。000002.SZ签订订单。000003.SZ签订订单。000004.SZ签订订单。";
    let first = members::case(1400, FACTS, "2026-11-17", "2026-11-30", None);
    let prior = members::verify(&first, None).unwrap();
    for cancelled in [false, true] {
        let (f, mut input) = inputs(
            1600,
            FACTS,
            "2026-12-01",
            "2026-12-29",
            Some(predecessor(first.run.id, &first.f, &first.prepared)),
        );
        for (i, row) in input.evaluation_features.iter_mut().enumerate() {
            if i % 2 == 1 {
                for point in &mut row.residuals {
                    point.residual = Some(n::store(
                        -n::number(point.residual.as_ref().unwrap()).unwrap(),
                    ));
                }
            }
        }
        let c = members::finish(1600, f, input, cancelled.then_some(MemberStop::Cancelled));
        let p = members::verify(&c, Some(&prior)).unwrap();
        let mut cases = at_source(&members::context(&c), &members::observation(&c).members);
        if cancelled {
            partial_members(&mut cases);
        }
        let (out, inventory) = member_output(&c, &p, &cases);
        assert_eq!(out.coverage.expected, Some(4));
        attach(&mut cases, &out.cells, &inventory);
        if cancelled {
            assert_eq!(out.counts.unknown, 4);
            assert_eq!(out.coverage.covered, 0);
            no_training(&cases);
        } else {
            assert_eq!(out.counts.independently_failed, 4);
            assert_eq!(out.coverage.covered, 4);
            assert_eq!(
                out.cells[0].value,
                ComparisonFeatureValue::Observed { value: "0".into() }
            );
            ready(&cases, &out.cells);
        }
    }
}
