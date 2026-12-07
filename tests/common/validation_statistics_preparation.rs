//! Complete actual input assembly for persistence tests; all classification uses production rules.
use dx::{
    application::{
        error::{AppError, Result},
        validation_dependencies::ValidationDependencySource,
        validation_dependency_graph::prepare_validation_dependency_graph,
        validation_dependency_inventory::ValidationDependencyCollector,
        validation_dependency_projection::project_validation_dependencies,
        validation_evaluation_pages::ValidationEvaluationProgress,
        validation_input_reads::{
            ValidationInputQuery, ValidationInputReader, ValidationInputRepository,
        },
        validation_parent_plan::{ValidationParentStageKind, ValidationSourceCoordination},
        validation_planning_inventory::{ValidationPlanningInventory, ValidationPlanningOutcome},
        validation_planning_source::ValidationPlanningSource,
        validation_product_catalog::ValidationProductCatalog,
        validation_registration::ValidationRegistration,
        validation_statistics_encoding::ValidationStatisticsEncoding,
        validation_strata_inventory::prepare_validation_strata_inventory,
        validation_strata_population::{ValidationStrataCollector, ValidationStrataPopulation},
        validation_stratification::ValidationStratificationDay,
        validation_work_plan::ValidationStatisticsPlan,
    },
    infrastructure::facts::PgStore,
};
use std::time::{Duration, Instant};

fn budget(maximum: usize, parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |sum, part| {
        sum.checked_add(*part)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| {
                dx::domain::error::DomainError::new(
                    "capacity_exceeded",
                    "fixture",
                    "shared fixture bound",
                )
                .into()
            })
    })
}
fn size(value: &impl serde::Serialize, maximum: usize) -> Result<usize> {
    budget(
        maximum,
        &[serde_json::to_vec(value)
            .expect("fixture value serializes")
            .len()],
    )
}

/// Read and classify every source/page once, retaining only compact source/dependency/population facts.
/// Day material shares the input reader's original RR; the second store is a compatibility argument.
pub(super) async fn prepare(
    inputs: &PgStore,
    _days: &PgStore,
    registration: &ValidationRegistration,
) -> Result<(
    ValidationStatisticsEncoding,
    usize,
    ValidationStatisticsPlan,
)> {
    let request = registration.document().request();
    let parent = registration.document().parent();
    let rules = &request.rules;
    let limit = rules.maximum_frozen_bytes;
    let deadline = Instant::now() + Duration::from_secs(request.retry.unit_timeout_seconds.into());
    let check = || {
        if Instant::now() < deadline {
            Ok(())
        } else {
            Err(AppError::WorkTimeout)
        }
    };
    let mut references: Vec<ValidationPlanningSource> = Vec::new();
    let mut populations: Vec<ValidationStrataPopulation> = Vec::new();
    let mut graph = ValidationDependencyCollector::new(
        &request.manifest,
        registration.retained_bytes(),
        &check,
    )?;
    let mut source_bytes = registration.source_bytes_used();
    let mut visits = registration.reference_visits();
    let mut compact = 0;
    for stage in parent.stages() {
        let ValidationParentStageKind::Source {
            source_index,
            scenario_id,
            coordination,
            ..
        } = &stage.work
        else {
            continue;
        };
        let ValidationSourceCoordination::RetrospectiveReview { comparison } =
            coordination.as_ref()
        else {
            panic!("this shared integration fixture requires actual retrospective sources");
        };
        assert_eq!(*source_index, references.len());
        let held = budget(
            limit,
            &[
                registration.retained_bytes(),
                compact,
                graph.retained_bytes()?,
            ],
        )?;
        check()?;
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .as_secs()
            .max(1) as u32;
        let reader = inputs
            .validation_inputs(
                ValidationInputQuery {
                    protocol_id: registration.job().id,
                    scenario_id,
                    comparison,
                    reserved_bytes: held,
                    previous_source_bytes: source_bytes,
                    previous_visits: visits,
                    timeout_seconds: remaining.min(300),
                },
                &check,
            )
            .await?;
        let mut physical_visits = reader.usage()?.reference_visits;
        visits = physical_visits;
        let (reference, population) = {
            let actual = reader.inputs();
            let source = actual.source(held, &check)?;
            let dependencies =
                ValidationDependencySource::bind(&source, actual.original().research(), 0, &check)?;
            let reference = ValidationPlanningSource::capture(
                &request.manifest,
                &source,
                visits,
                dependencies.retained_bytes(),
                &check,
            )?;
            visits = reference.reference_visits();
            let mut population = ValidationStrataCollector::new(
                request,
                &source,
                &dependencies,
                visits,
                reference.retained_bytes(),
                &check,
            )?;
            visits = population.reference_visits();
            let held_days = budget(
                limit,
                &[
                    source.retained_bytes(),
                    dependencies.retained_bytes(),
                    population.retained_bytes()?,
                    reference.retained_bytes(),
                ],
            )?;
            reader
                .market_days(held_days, &mut |prices, market, reader_workspace| {
                    let next = reader.usage()?.reference_visits;
                    visits = budget(rules.maximum_visits, &[visits, next - physical_visits])?;
                    physical_visits = next;
                    let material = size(&(prices, market), limit)?;
                    let day = ValidationStratificationDay::prepare(
                        request,
                        &source,
                        prices,
                        market,
                        visits,
                        dependencies.retained_bytes()
                            + population.retained_bytes()?
                            + reference.retained_bytes()
                            + reader_workspace,
                        &check,
                    )?;
                    population.accept_day(
                        &day,
                        day.reference_visits(),
                        material + reference.retained_bytes() + reader_workspace,
                        &check,
                    )?;
                    visits = population.reference_visits();
                    budget(
                        limit,
                        &[
                            source.retained_bytes(),
                            dependencies.retained_bytes(),
                            population.retained_bytes()?,
                            reference.retained_bytes(),
                        ],
                    )
                })
                .await?;
            assert_eq!(population.accepted_days(), reference.days().len());
            let mut scan = ValidationEvaluationProgress::new(&source)?;
            for ordinal in 0..source.view().plan.input_pages().len() {
                let held_page = budget(
                    limit,
                    &[
                        population.retained_bytes()?,
                        dependencies.retained_bytes(),
                        source.retained_bytes(),
                        reference.retained_bytes(),
                    ],
                )?;
                let raw = reader.page(ordinal, held_page).await?;
                let next = reader.usage()?.reference_visits;
                visits = budget(rules.maximum_visits, &[visits, next - physical_visits])?;
                physical_visits = next;
                let page = scan.accept(
                    raw.input(),
                    raw.prediction(),
                    raw.publication(),
                    dependencies.retained_bytes()
                        + population.retained_bytes()?
                        + reference.retained_bytes(),
                    &check,
                )?;
                population.accept_page(
                    &page,
                    visits,
                    raw.retained_bytes() + reference.retained_bytes(),
                    &check,
                )?;
                visits = population.reference_visits();
            }
            let scan = scan.finish(&check)?;
            let complete = population.finish(&scan, visits, reference.retained_bytes(), &check)?;
            assert_eq!(
                complete.rows().len(),
                source.view().original.counts.registered
            );
            assert_eq!(
                complete.scan().pages(),
                source.view().plan.input_pages().len()
            );
            visits = complete.reference_visits();
            drop(population);
            let projection = project_validation_dependencies(
                &dependencies,
                complete.retained_bytes() + reference.retained_bytes(),
                &check,
            )?;
            graph.accept(
                &source,
                projection,
                registration.retained_bytes()
                    + compact
                    + complete.retained_bytes()
                    + reference.retained_bytes(),
                &check,
            )?;
            eprintln!(
                "statistics actual preparation: source={source_index}, original_rows={}, pages={}, all days/models/dependencies retained",
                complete.rows().len(),
                complete.scan().pages()
            );
            (reference, complete)
        };
        let read = reader.close().await?;
        source_bytes = read.source_bytes;
        visits = budget(
            rules.maximum_visits,
            &[visits, read.reference_visits - physical_visits],
        )?;
        compact = budget(
            limit,
            &[
                compact,
                reference.retained_bytes(),
                population.retained_bytes(),
            ],
        )?;
        references.push(reference);
        populations.push(population);
    }
    let outcomes: Vec<_> = references
        .iter()
        .map(ValidationPlanningOutcome::Published)
        .collect();
    let population_bytes = populations
        .iter()
        .map(ValidationStrataPopulation::retained_bytes)
        .sum::<usize>();
    let other = budget(
        limit,
        &[
            registration.retained_bytes(),
            population_bytes,
            graph.retained_bytes()?,
        ],
    )?;
    let inventory =
        ValidationPlanningInventory::new(request, parent, &outcomes, visits, other, &check)?;
    let catalog = ValidationProductCatalog::new(
        request,
        &inventory,
        inventory.reference_visits(),
        other,
        &check,
    )?;
    let graph_inputs = graph.finish(
        registration.retained_bytes() + catalog.retained_bytes() + population_bytes,
        &check,
    )?;
    let dependency_graph = prepare_validation_dependency_graph(
        &graph_inputs,
        registration.retained_bytes() + catalog.retained_bytes() + population_bytes,
        &check,
    )?;
    let visits = budget(
        rules.maximum_visits,
        &[
            catalog.reference_visits(),
            dependency_graph.scopes().reference_visits,
        ],
    )?;
    let populations: Vec<_> = populations.iter().collect();
    let strata = prepare_validation_strata_inventory(
        &catalog,
        &populations,
        Some(&dependency_graph),
        visits,
        registration.retained_bytes(),
        &check,
    )?;
    let plan = ValidationStatisticsPlan::new(
        &catalog,
        &strata,
        strata.reference_visits(),
        registration.retained_bytes(),
        &check,
    )?;
    assert_eq!(
        plan.coordination_units_upper_bound(),
        parent.coordination_units_upper_bound()
    );
    assert!(plan.total_work_units_upper_bound() <= 1024);
    let encoding = ValidationStatisticsEncoding::new(
        &catalog,
        &strata,
        &plan,
        plan.reference_visits(),
        registration.retained_bytes(),
        &check,
    )?;
    assert_eq!(encoding.protocol_hash(), parent.protocol_hash());
    assert_eq!(encoding.parent_hash(), parent.content_hash());
    eprintln!(
        "statistics complete actual plan: sources={}, units={}, original parent/hash and all scopes preserved",
        references.len(),
        plan.units().len()
    );
    Ok((encoding, source_bytes, plan))
}
