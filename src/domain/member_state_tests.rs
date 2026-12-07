use super::*;
use crate::domain::{
    member_null::{MemberStop, evaluate_response},
    member_pools::{
        PreviousMembership, PriorMemberAssessment,
        tests::{calendar, fixture as pool_fixture, report},
    },
    member_reference::{FrozenReferences, freeze_references, relative_strength, tests::feature},
    member_response::{prepare_responses, tests::fixture},
    member_window::{MemberWindow, WindowStatus},
    record::Validity,
};
use uuid::Uuid;
struct StateFixture {
    request: MemberRunRequest,
    pools: FrozenPools,
    core: Vec<CoreAssessment>,
    response: ResponseEvaluation,
    strength: Vec<RelativeStrength>,
    evaluation: CandidateReport,
    references: FrozenReferences,
    window: MemberWindow,
}

#[test]
fn archived_responsive_confirmation_uses_original_business_identity() {
    let mut f = StateFixture::new();
    f.request.numeric_environment = "b".repeat(64);
    let original_build = "c".repeat(64);
    let business = f.request.business_hash_recorded(&original_build).unwrap();
    let response_hash = content_hash(&f.response).unwrap();
    let out = derive_members_recorded(
        &f.request,
        &original_build,
        MemberStateInputs {
            pools: &f.pools,
            core: &f.core,
            response: &f.response,
            strength: &f.strength,
            evaluation: &f.evaluation,
            calendar: &calendar(),
        },
    )
    .unwrap();
    assert!(f.run().is_err());
    for row in out {
        assert_eq!(row.membership, MemberRole::Responsive);
        assert_eq!(row.confirmations.len(), 1);
        let ConfirmationBasis::Responsive {
            validation_hash,
            session_date,
        } = &row.confirmations[0].basis
        else {
            panic!("responsive proof required")
        };
        assert_eq!(
            *validation_hash,
            content_hash(&(&business, &response_hash, &row.security_id)).unwrap()
        );
        assert_eq!(*session_date, f.evaluation.session_date);
    }
}
impl StateFixture {
    fn new() -> Self {
        let base = pool_fixture();
        let (mut pools, _, window) = fixture();
        pools.discovery.truncate(4);
        pools.validation.clear();
        let features = (1..=4)
            .map(|i| feature(&format!("{i:06}.SZ"), window.freeze_date, "1000000", "0.01"))
            .collect::<Vec<_>>();
        let references =
            freeze_references(&pools, window.freeze_date, &features, &base.request.rules).unwrap();
        let prepared =
            prepare_responses(&pools, &references, &window, &base.request.rules).unwrap();
        let response = evaluate_response(&prepared, &base.request.rules, || None).unwrap();
        let core = pools
            .discovery
            .iter()
            .map(|m| CoreAssessment {
                security_id: m.security_id.clone(),
                eligible: false,
                conflict: false,
                confirmations: vec![],
                links: vec![],
            })
            .collect();
        let mut out = Self {
            request: base.request,
            pools,
            core,
            response,
            strength: vec![],
            evaluation: base.evaluation,
            references,
            window,
        };
        out.refresh_strength();
        out
    }
    fn refresh_strength(&mut self) {
        let codes = self
            .pools
            .discovery
            .iter()
            .map(|m| m.security_id.clone())
            .chain(
                self.pools
                    .prior_assessments
                    .iter()
                    .map(|m| m.security_id.clone()),
            )
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let features = codes
            .iter()
            .map(|code| feature(code, self.evaluation.session_date, "1000000", "0.01"))
            .collect::<Vec<_>>();
        self.strength = relative_strength(
            &codes,
            &self.references,
            self.evaluation.session_date,
            &features,
            &self.request.rules,
        )
        .unwrap();
    }
    fn run(&self) -> Result<Vec<MemberState>> {
        derive_members(
            &self.request,
            &self.pools,
            &self.core,
            &self.response,
            &self.strength,
            &self.evaluation,
            &calendar(),
        )
    }
}
#[test]
fn bootstrap_can_confirm_response_only_at_evaluation_and_feed_a_later_pool() {
    let f = StateFixture::new();
    let out = f.run().unwrap();
    assert!(out.iter().all(
        |m| m.membership == MemberRole::Responsive && m.valid_from == Some(f.evaluation.as_of)
    ));
    assert!(out.iter().all(|m| m.strength.status == "unknown"));
    assert!(f.pools.validation.is_empty());
    let mut later = pool_fixture();
    later.freeze = report(2, "2026-12-01");
    later.evaluation = report(3, "2026-12-01");
    later.request.evaluation_context.as_of = later.evaluation.as_of;
    later.request.previous_member_run_id = Some(Uuid::from_u128(55));
    later.calendar.days.insert(later.freeze.session_date, true);
    later.calendar.to = "2026-12-02".parse().unwrap();
    later.calendar.source_content_hash = content_hash(&later.calendar.days).unwrap();
    later.previous = Some(PreviousMembership {
        id: Uuid::from_u128(55),
        origin: f.pools.origin.clone(),
        as_of: f.evaluation.as_of,
        mode: f.evaluation.mode,
        sealed: true,
        content_hash: Some(content_hash(&out).unwrap()),
        members: prior_members(&out),
    });
    assert_eq!(later.pools().unwrap().validation.len(), 4);
    // The original frozen pool is unchanged and remains without confirmed references.
    assert!(f.pools.validation.is_empty());
}
#[test]
fn expired_confirmation_needs_new_proof_and_partial_or_immature_results_cannot_promote() {
    let mut f = StateFixture::new();
    let old = Confirmation {
        confirmed_at: "2026-10-30T08:00:00Z".parse().unwrap(),
        basis: ConfirmationBasis::Responsive {
            validation_hash: "e".repeat(64),
            session_date: "2026-10-30".parse().unwrap(),
        },
    };
    f.pools.prior_assessments = vec![PriorMemberAssessment {
        security_id: "000001.SZ".into(),
        active: vec![old],
        excluded_reasons: vec![],
    }];
    let full = f.response.clone();
    let prepared = prepare_responses(&f.pools, &f.references, &f.window, &f.request.rules).unwrap();
    f.response =
        evaluate_response(&prepared, &f.request.rules, || Some(MemberStop::TimeBudget)).unwrap();
    let expired = f.run().unwrap();
    assert_eq!(expired[0].membership, MemberRole::Candidate);
    assert!(expired[0].reasons.contains(&"confirmation_expired".into()));
    f.response.results[0].passed = true;
    assert!(f.run().is_err());
    f.response = full;
    let renewed = f.run().unwrap();
    assert_eq!(renewed[0].valid_from, Some(f.evaluation.as_of));
    assert_eq!(renewed[0].confirmations.len(), 1);
    f.window.status = WindowStatus::WaitingWindow;
    f.window.dates.pop();
    for s in f.window.series.values_mut() {
        s.residuals.pop();
    }
    f.response = evaluate_response(
        &prepare_responses(&f.pools, &f.references, &f.window, &f.request.rules).unwrap(),
        &f.request.rules,
        || None,
    )
    .unwrap();
    let waiting = f.run().unwrap();
    assert!(
        waiting
            .iter()
            .all(|m| m.membership == MemberRole::Candidate)
    );
    assert!(waiting[0].reasons.contains(&"waiting_window".into()));
}
#[test]
fn core_priority_prior_only_continuity_and_current_conflict_remain_separate() {
    let mut f = StateFixture::new();
    let link = "a".repeat(64);
    let new_core = Confirmation {
        confirmed_at: f.evaluation.as_of,
        basis: ConfirmationBasis::CoreNews {
            link_id: link.clone(),
            published_at: "2026-11-17T08:00:00Z".parse().unwrap(),
        },
    };
    f.core[0].eligible = true;
    f.core[0].confirmations = vec![new_core];
    f.core[0].links = vec![crate::domain::member_core::CoreLinkAssessment {
        link_id: link.clone(),
        eligible: true,
        reasons: vec![],
    }];
    let business = Confirmation {
        confirmed_at: "2026-10-30T08:00:00Z".parse().unwrap(),
        basis: ConfirmationBasis::CoreBusiness {
            link_id: link,
            validity: Validity {
                valid_from: "2026-10-01T00:00:00Z".parse().unwrap(),
                valid_to: None,
            },
        },
    };
    f.pools.prior_assessments = vec![PriorMemberAssessment {
        security_id: "000008.SZ".into(),
        active: vec![business.clone()],
        excluded_reasons: vec![],
    }];
    f.refresh_strength();
    let out = f.run().unwrap();
    assert_eq!(out[0].membership, MemberRole::Core);
    assert_eq!(out[0].confirmations.len(), 2);
    assert_eq!(out[4].membership, MemberRole::Core);
    assert!(!out[4].discovered);
    assert!(out[4].response.is_none());
    assert_eq!(out[4].valid_from, Some(business.confirmed_at));
    f.pools.prior_assessments.push(PriorMemberAssessment {
        security_id: "000001.SZ".into(),
        active: vec![business],
        excluded_reasons: vec![],
    });
    f.core[0].conflict = true;
    f.core[0].eligible = false;
    f.core[0].confirmations.clear();
    let conflict = f.run().unwrap();
    assert_eq!(conflict[0].membership, MemberRole::Responsive);
    assert!(
        conflict[0]
            .reasons
            .contains(&"prior_core_conflicted_by_current_evidence".into())
    );
}
