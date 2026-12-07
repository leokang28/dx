mod common;
use dx::domain::{record::Operation, selection::*, time::TimeEvidence};
use uuid::Uuid;
fn revision(key: &str) -> Revision {
    Revision {
        id: Uuid::new_v4(),
        record: common::news(key),
    }
}
#[test]
fn visibility_precedes_order_and_retractions_never_resurrect() {
    let a = revision("1");
    let mut b = revision("2");
    b.record.times.version_published_at = TimeEvidence::Trusted {
        at: "2026-01-05T02:00:00Z".parse().unwrap(),
        evidence: "fixture".into(),
    };
    let policies = common::policies();
    let mut ctx = common::context(Uuid::new_v4(), "2026-01-05T01:30:00Z");
    assert_eq!(
        select(vec![b.clone(), a.clone()], &ctx, &policies)
            .unwrap()
            .selected[0]
            .id,
        a.id
    );
    ctx.as_of = "2026-01-05T02:00:00Z".parse().unwrap();
    assert_eq!(
        select(vec![b.clone(), a.clone()], &ctx, &policies)
            .unwrap()
            .selected[0]
            .id,
        b.id
    );
    b.record.operation = Operation::Retract;
    b.record.retraction_reason = Some("fixture".into());
    let result = select(vec![b.clone(), a], &ctx, &policies).unwrap();
    assert!(result.selected.is_empty());
    assert_eq!(result.retracted[0].id, b.id);
}
#[test]
fn unknown_revision_order_conflicts_instead_of_using_arrival_order() {
    let a = revision("1");
    let mut b = revision("2");
    b.record.source_order = None;
    let ctx = common::context(Uuid::new_v4(), "2026-01-05T03:00:00Z");
    let result = select(vec![b, a], &ctx, &common::policies()).unwrap();
    assert!(result.selected.is_empty());
    assert_eq!(result.conflicts[0].len(), 2);
}
