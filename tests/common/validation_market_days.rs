//! Range-specific assertions reuse an already opened original input and its real database fixture.
use dx::{
    application::{
        comparison_feature_sources::ComparisonMaterialKind,
        comparison_market_sources::ComparisonMarketRepository, error::AppError,
        validation_input_reads::ValidationInputReader,
        validation_planning_source::ValidationPlanningSource,
    },
    domain::validation_rules::ValidationRules,
    infrastructure::facts::PgStore,
};

pub(super) async fn assert_range(
    reader: &(impl ValidationInputReader + Sync),
    store: &PgStore,
    reserved: usize,
) {
    let limit = ValidationRules::baseline().maximum_frozen_bytes;
    let before = reader.usage().unwrap();
    assert_eq!(
        reader
            .market_days(limit, &mut |_, _, _| panic!("over-budget callback"))
            .await
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(reader.usage().unwrap(), before);
    let original = reader.inputs().original().origin();
    let source = reader
        .inputs()
        .source(reserved, &|| reader.check())
        .unwrap();
    let reference = ValidationPlanningSource::capture(
        &reader.inputs().registration().document().request().manifest,
        &source,
        before.reference_visits,
        0,
        &|| reader.check(),
    )
    .unwrap();
    let days = reference.days();
    let first = if days.is_empty() {
        None
    } else {
        Some(
            store
                .comparison_price_market_day(&original.view().configuration, 0)
                .await
                .unwrap(),
        )
    };
    let expected_bytes = serde_json::to_vec(&first).unwrap().len();
    // The source binding and full parity encodings remain charged during the callback.
    let held = reserved + source.retained_bytes() + reference.retained_bytes() + 4 * expected_bytes;
    if !days.is_empty() {
        let mut callbacks = 0;
        assert_eq!(
            reader
                .market_days(held, &mut |_, _, _| {
                    callbacks += 1;
                    Err(AppError::WorkTimeout)
                })
                .await
                .unwrap_err()
                .code(),
            "work_timeout"
        );
        assert_eq!(callbacks, 1);
        assert!(reader.usage().unwrap().source_bytes > before.source_bytes);
        assert_eq!(
            reader
                .market_days(held, &mut |_, _, _| Ok(usize::MAX))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    let mut costs = Vec::new();
    for _ in 0..2 {
        let before = reader.usage().unwrap();
        let mut ordinal = 0;
        reader
            .market_days(held, &mut |prices, market, other| {
                let expected = &days[ordinal];
                assert_eq!(prices.ordinal(), ordinal);
                assert_eq!(market.ordinal(), ordinal);
                assert_eq!(
                    prices.content_hash(),
                    expected.source_material_hashes[&ComparisonMaterialKind::Price]
                );
                assert_eq!(
                    market.content_hash(),
                    expected.source_material_hashes[&ComparisonMaterialKind::Market]
                );
                if ordinal == 0 {
                    let pair = first.as_ref().unwrap();
                    assert!(held + other + 3 * expected_bytes < limit);
                    assert_eq!(
                        serde_json::to_value((prices, market)).unwrap(),
                        serde_json::to_value(pair).unwrap()
                    );
                }
                ordinal += 1;
                Ok(held)
            })
            .await
            .unwrap();
        assert_eq!(ordinal, days.len());
        let after = reader.usage().unwrap();
        costs.push((
            after.source_bytes - before.source_bytes,
            after.reference_visits - before.reference_visits,
        ));
    }
    // Every invocation starts a new local cache, preserving cumulative physical-read accounting.
    assert_eq!(costs[0], costs[1]);
    if !days.is_empty() {
        assert!(costs[0].0 > 0 && costs[0].1 > 0);
    }
}
