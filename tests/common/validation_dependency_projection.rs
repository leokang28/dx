//! Additional assertions on the existing complete and empty dependency sources.
use dx::{
    application::{
        validation_dependencies::ValidationDependencySource,
        validation_dependency_projection::project_validation_dependencies,
    },
    domain::{error::DomainError, policy::content_hash},
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn assert_projection(source: &ValidationDependencySource<'_>) {
    let original = source.preparation();
    let lineage = &source.original_source().lineage;
    let before = content_hash(&(original, source.original_source())).unwrap();
    let calls = AtomicUsize::new(0);
    let result = project_validation_dependencies(source, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    assert_eq!(result.source_hash(), source.source_hash());
    assert_eq!(result.dependency_source_hash(), source.content_hash());
    let facts = result.facts();
    assert_eq!(
        facts.original_dependency_hash,
        original.dependencies.content_hash
    );
    assert_eq!(facts.original_counts, original.dependencies.counts);
    assert_eq!(facts.rows.len(), original.samples.len());
    assert_eq!(
        facts.groups.len(),
        original.dependencies.combined_groups.len()
    );
    assert_eq!(facts.aliases.len(), lineage.sources.len());
    assert_eq!(
        content_hash(&facts.calendar).unwrap(),
        content_hash(&source.original_source().calendar).unwrap()
    );
    for (i, row) in facts.rows.iter().enumerate() {
        let position = &original.samples[i];
        let dep = &original.dependencies.samples[i];
        assert_eq!(row.ordinal, i);
        assert_eq!(row.sample_id, position.sample_id);
        assert_eq!(row.sample_hash, position.sample_hash);
        assert_eq!(row.snapshot_id, dep.input.snapshot_id);
        assert_eq!(
            row.isolation,
            original.isolation.samples[position.isolation]
        );
        assert_eq!(row.dependency_eligible, dep.partition_eligible);
        assert_eq!(row.cross_partition_overlaps, dep.cross_partition_overlaps);
        assert_eq!(
            facts.groups[row.combined_group].original_group_id,
            dep.combined_group_id
        );
        let snapshot = lineage
            .snapshots
            .iter()
            .find(|s| s.snapshot_id == row.snapshot_id)
            .unwrap();
        assert_eq!(row.session_date, snapshot.context.session_date);
        assert_eq!(
            row.observation_id,
            content_hash(&(
                "validation-daily-observation-v1",
                snapshot.context.session_date,
                &snapshot.observation.origin,
                &snapshot.observation.members
            ))
            .unwrap()
        );
    }
    for (group, old) in facts
        .groups
        .iter()
        .zip(&original.dependencies.combined_groups)
    {
        assert_eq!(group.original_group_id, old.group_id);
        assert_eq!(group.sample_indices, old.sample_indices);
    }
    for alias in &facts.aliases {
        let old = lineage
            .sources
            .iter()
            .find(|s| {
                s.reference.run_id == alias.run_id && s.reference.snapshot_id == alias.snapshot_id
            })
            .unwrap();
        assert_eq!(alias.run_hash, old.run_hash);
        assert_eq!(alias.snapshot_hash, old.snapshot_hash);
        assert!(
            facts.groups[alias.combined_group]
                .ancestor_snapshot_ids
                .contains(&alias.snapshot_id)
        );
    }
    assert!(project_validation_dependencies(source, usize::MAX, &|| Ok(())).is_err());
    let count = calls.load(Ordering::SeqCst);
    for fail_at in [0, count / 2, count - 1] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            project_validation_dependencies(source, result.retained_bytes(), &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == fail_at {
                    Err(DomainError::new("cancelled", "synthetic", "cancelled").into())
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "cancelled"
        );
    }
    let again =
        project_validation_dependencies(source, result.retained_bytes(), &|| Ok(())).unwrap();
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&again).unwrap()
    );
    assert_eq!(
        content_hash(&(original, source.original_source())).unwrap(),
        before
    );
}
