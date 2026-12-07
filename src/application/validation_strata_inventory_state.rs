//! Borrow original classification and graph rows; never recompute connectivity or representatives.
use super::super::validation_product_catalog::ValidationCatalogScope;
use super::*;
use crate::domain::{
    comparison_features::ComparisonFeatureValue,
    validation_dependency_graph::ValidationDependencyGraph,
    validation_dependency_projection::ValidationDependencyFacts,
    validation_dependency_scopes::{
        ValidationDependencyRowReference, ValidationDependencyScopes, counts,
    },
};

pub(super) struct Input<'a> {
    pub source_hash: &'a str,
    pub days: &'a [ValidationStrataDayReference],
    pub rows: &'a [ValidationStrataRow],
}
pub(super) struct OriginalGraph<'a> {
    pub facts: &'a [&'a ValidationDependencyFacts],
    pub graph: &'a ValidationDependencyGraph,
    pub scopes: &'a ValidationDependencyScopes,
}
struct Workspace {
    held: usize,
    allocated: usize,
}
impl Workspace {
    fn charge(&mut self, n: usize) -> Result<()> {
        let max = ValidationRules::baseline().maximum_frozen_bytes;
        let next = budget(max, &[self.allocated, n])?;
        budget(max, &[self.held, next, SCRATCH])?;
        self.allocated = next;
        Ok(())
    }
}
fn reason(
    map: &mut BTreeMap<String, usize>,
    key: &str,
    n: usize,
    work: &mut Workspace,
) -> Result<()> {
    if let Some(total) = map.get_mut(key) {
        *total += n;
        return Ok(());
    }
    work.charge(budget(
        ValidationRules::baseline().maximum_frozen_bytes,
        &[key.len(), 192],
    )?)?;
    map.insert(key.to_owned(), n);
    Ok(())
}
fn observe(
    counts: &mut ValidationStrataDenominators,
    row: &ValidationStrataRow,
    day: &ValidationStrataDayReference,
    candidate: &ValidationStrataCandidate,
    work: &mut Workspace,
    visits: &mut usize,
    check: Check<'_>,
) -> Result<()> {
    tick(visits, check)?;
    counts.rows.registered += 1;
    counts.rows.population += usize::from(candidate.population_member);
    counts.rows.known_labels += usize::from(row.known_label);
    counts.rows.unknown_labels += usize::from(!row.known_label);
    counts.rows.partition_eligible += usize::from(row.partition_eligible);
    counts.members += candidate.member_count;
    counts.observed_amounts += candidate.observed_amounts;
    counts.numerical_failures += usize::from(candidate.numerical_error.is_some());
    for (key, n) in &candidate.missing_member_reasons {
        tick(visits, check)?;
        reason(&mut counts.missing_member_reasons, key, *n, work)?;
    }
    if let Some(key) = &candidate.liquidity_reason {
        reason(&mut counts.liquidity_unavailable_reasons, key, 1, work)?;
    }
    match &day.market.value {
        ComparisonFeatureValue::Observed { .. } => (),
        ComparisonFeatureValue::Missing { reason: key }
        | ComparisonFeatureValue::NotApplicable { reason: key }
        | ComparisonFeatureValue::KnownAbsence { reason: key } => {
            reason(&mut counts.market_unavailable_reasons, key, 1, work)?;
        }
    }
    for (i, history) in day.historical.iter().enumerate() {
        reason(
            &mut counts.historical_unavailable_reasons[i],
            &history.reason,
            1,
            work,
        )?;
    }
    Ok(())
}

#[derive(Default)]
struct Counter {
    physical: ValidationStrataDenominators,
    represented: ValidationStrataDenominators,
    groups: BTreeMap<usize, usize>,
}
// Index 0 is the full denominator; 1..=4 market, 5..=8 liquidity, 9..=10 historical unknown.
pub(super) struct Accumulator {
    cells: [Counter; 11],
}
impl Accumulator {
    fn new(work: &mut Workspace) -> Result<Self> {
        work.charge(16 * 1024)?;
        Ok(Self {
            cells: std::array::from_fn(|_| Counter::default()),
        })
    }
    fn observe(
        &mut self,
        input: Observation<'_>,
        work: &mut Workspace,
        visits: &mut usize,
        check: Check<'_>,
    ) -> Result<()> {
        let Observation {
            row,
            day,
            candidate,
            group,
            representative,
        } = input;
        for index in [
            0,
            1 + band_index(day.market_band),
            5 + band_index(candidate.liquidity),
            9,
            10,
        ] {
            let c = &mut self.cells[index];
            observe(&mut c.physical, row, day, candidate, work, visits, check)?;
            if representative {
                let group = group
                    .ok_or_else(|| conflict("validation_strata_inventory_representative_graph"))?;
                observe(&mut c.represented, row, day, candidate, work, visits, check)?;
                if !c.groups.contains_key(&group) {
                    work.charge(192)?;
                }
                *c.groups.entry(group).or_default() += 1;
            }
        }
        Ok(())
    }
    fn finish(
        self,
        complete_graph: bool,
        work: &mut Workspace,
        visits: &mut usize,
        check: Check<'_>,
    ) -> Result<ValidationStrataSummary> {
        let mut cells = Vec::with_capacity(11);
        for cell in self.cells {
            tick(visits, check)?;
            work.charge(
                cell.groups
                    .len()
                    .checked_mul(64)
                    .ok_or_else(|| capacity("validation_strata_inventory_groups"))?,
            )?;
            let dependencies = if complete_graph {
                let result = counts(cell.physical.rows.registered, cell.groups, &mut || {
                    tick(visits, check)
                })?;
                if result.representative_rows != cell.represented.rows.registered {
                    return Err(
                        conflict("validation_strata_inventory_representative_counts").into(),
                    );
                }
                Some(result)
            } else {
                None
            };
            cells.push(ValidationStrataCounts {
                physical: cell.physical,
                represented: complete_graph.then_some(cell.represented),
                dependencies,
            });
        }
        let total = cells.remove(0);
        let categories = [
            (Dimension::Market, Band::Low),
            (Dimension::Market, Band::Middle),
            (Dimension::Market, Band::High),
            (Dimension::Market, Band::Unknown),
            (Dimension::Liquidity, Band::Low),
            (Dimension::Liquidity, Band::Middle),
            (Dimension::Liquidity, Band::High),
            (Dimension::Liquidity, Band::Unknown),
            (Dimension::HistoricalRegime, Band::Unknown),
            (Dimension::HistoricalIndustry, Band::Unknown),
        ];
        let buckets = categories
            .into_iter()
            .zip(cells)
            .map(|((dimension, band), counts)| ValidationStrataBucket {
                dimension,
                band,
                counts,
                availability: if matches!(
                    dimension,
                    Dimension::HistoricalRegime | Dimension::HistoricalIndustry
                ) {
                    ValidationStrataAvailability::UnsupportedOriginalHistory
                } else {
                    ValidationStrataAvailability::ClassifiedOriginalRows
                },
            })
            .collect();
        Ok(ValidationStrataSummary { total, buckets })
    }
}
fn band_index(band: Band) -> usize {
    match band {
        Band::Low => 0,
        Band::Middle => 1,
        Band::High => 2,
        Band::Unknown => 3,
    }
}
struct Observation<'a> {
    row: &'a ValidationStrataRow,
    day: &'a ValidationStrataDayReference,
    candidate: &'a ValidationStrataCandidate,
    group: Option<usize>,
    representative: bool,
}
type Diagnostics = BTreeMap<Purpose, ValidationStrataSummary>;

pub(super) fn summarize(
    scopes: &[ValidationCatalogScope],
    sources: &[Option<Input<'_>>],
    graph: Option<&OriginalGraph<'_>>,
    held: usize,
    visits: &mut usize,
    check: Check<'_>,
) -> Result<(Vec<Option<Diagnostics>>, Vec<ValidationStrataScope>)> {
    let mut work = Workspace { held, allocated: 0 };
    let main_sources = &scopes
        .first()
        .filter(|s| matches!(s.scope, ValidationHypothesisScope::MainTests {}))
        .ok_or_else(|| conflict("validation_strata_inventory_main_scope"))?
        .input_sources;
    if graph.is_some_and(|g| {
        g.facts.len() != sources.len()
            || g.scopes.main_representatives.len() != sources.len()
            || g.scopes.source_test_representatives.len() != sources.len()
    }) {
        return Err(conflict("validation_strata_inventory_graph_sources").into());
    }
    let mut main = Accumulator::new(&mut work)?;
    let mut diagnostics = Vec::with_capacity(sources.len());
    let mut local_tests = Vec::with_capacity(sources.len());
    for (source_index, source) in sources.iter().enumerate() {
        tick(visits, check)?;
        let Some(source) = source else {
            diagnostics.push(None);
            local_tests.push(None);
            continue;
        };
        let is_main = main_sources.contains(&source_index);
        let mut purposes = Purpose::ALL
            .into_iter()
            .map(|purpose| Ok((purpose, Accumulator::new(&mut work)?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        let mut local = Accumulator::new(&mut work)?;
        for day in source.days {
            tick(visits, check)?;
            // Original classification evidence currently has no historical category bodies.
            if day
                .historical
                .iter()
                .any(|h| h.band != Band::Unknown || h.status != "unsupported")
            {
                return Err(conflict("validation_strata_inventory_historical_body").into());
            }
        }
        for (ordinal, row) in source.rows.iter().enumerate() {
            tick(visits, check)?;
            let day = source
                .days
                .get(row.day_ordinal)
                .ok_or_else(|| conflict("validation_strata_inventory_day"))?;
            let candidate = day
                .candidates
                .get(row.candidate_ordinal)
                .ok_or_else(|| conflict("validation_strata_inventory_candidate"))?;
            if row.ordinal != ordinal {
                return Err(conflict("validation_strata_inventory_row_order").into());
            }
            let (group, local_first, main_first) = match graph {
                Some(graph) => position(graph, source, source_index, row, candidate, is_main)?,
                None => (None, false, false),
            };
            purposes
                .get_mut(&row.purpose)
                .expect("all five purposes")
                .observe(
                    Observation {
                        row,
                        day,
                        candidate,
                        group,
                        representative: graph.is_some(),
                    },
                    &mut work,
                    visits,
                    check,
                )?;
            if row.purpose == Purpose::TestEvaluation {
                local.observe(
                    Observation {
                        row,
                        day,
                        candidate,
                        group,
                        representative: local_first,
                    },
                    &mut work,
                    visits,
                    check,
                )?;
                if is_main {
                    main.observe(
                        Observation {
                            row,
                            day,
                            candidate,
                            group,
                            representative: main_first,
                        },
                        &mut work,
                        visits,
                        check,
                    )?;
                }
            }
        }
        let local = local.finish(graph.is_some(), &mut work, visits, check)?;
        if graph.is_some_and(|g| {
            local.total.dependencies.as_ref() != Some(&g.scopes.source_test[source_index])
        }) {
            return Err(conflict("validation_strata_inventory_source_test_counts").into());
        }
        local_tests.push(Some(local));
        diagnostics.push(Some(
            purposes
                .into_iter()
                .map(|(purpose, accumulator)| {
                    Ok((
                        purpose,
                        accumulator.finish(graph.is_some(), &mut work, visits, check)?,
                    ))
                })
                .collect::<Result<_>>()?,
        ));
    }
    let main = main.finish(graph.is_some(), &mut work, visits, check)?;
    if graph.is_some_and(|g| main.total.dependencies.as_ref() != Some(&g.scopes.main_test)) {
        return Err(conflict("validation_strata_inventory_main_test_counts").into());
    }
    let mut result = Vec::with_capacity(scopes.len());
    for scope in scopes {
        tick(visits, check)?;
        let selected = if scope.no_alternative_selected {
            None
        } else {
            match &scope.scope {
                ValidationHypothesisScope::MainTests {} => Some(&main),
                ValidationHypothesisScope::ScenarioTest { .. } => {
                    if scope.input_sources.len() != 1 {
                        return Err(conflict("validation_strata_inventory_scope_source").into());
                    }
                    local_tests
                        .get(scope.input_sources[0])
                        .ok_or_else(|| conflict("validation_strata_inventory_scope_source"))?
                        .as_ref()
                }
            }
        };
        let mut test = if let Some(s) = selected {
            // Charge before copying aliases or the main aggregate; counts/keys and encoding coexist.
            let bytes = size(s, ValidationRules::baseline().maximum_frozen_bytes)?;
            work.charge(budget(
                ValidationRules::baseline().maximum_frozen_bytes,
                &[bytes, bytes, bytes, bytes, SCRATCH],
            )?)?;
            Some(s.clone())
        } else if scope.no_alternative_selected {
            None
        } else {
            Some(Accumulator::new(&mut work)?.finish(false, &mut work, visits, check)?)
        };
        if !scope.failed_input_sources.is_empty()
            && let Some(summary) = &mut test
        {
            for bucket in &mut summary.buckets {
                tick(visits, check)?;
                bucket.availability = ValidationStrataAvailability::IncompleteOriginalSources;
            }
        }
        let complete_physical_rows =
            if scope.no_alternative_selected || !scope.failed_input_sources.is_empty() {
                None
            } else {
                test.as_ref().map(|s| s.total.physical.rows.registered)
            };
        result.push(ValidationStrataScope {
            scope: scope.scope.clone(),
            input_sources: scope.input_sources.clone(),
            failed_input_sources: scope.failed_input_sources.clone(),
            no_alternative_selected: scope.no_alternative_selected,
            complete_physical_rows,
            test,
        });
    }
    tick(visits, check)?;
    Ok((diagnostics, result))
}

fn position(
    g: &OriginalGraph<'_>,
    input: &Input<'_>,
    source_index: usize,
    row: &ValidationStrataRow,
    candidate: &ValidationStrataCandidate,
    is_main: bool,
) -> Result<(Option<usize>, bool, bool)> {
    let facts = g.facts[source_index];
    let original = facts
        .rows
        .get(row.ordinal)
        .ok_or_else(|| conflict("validation_strata_inventory_graph_row"))?;
    let mapping = g
        .graph
        .source_groups
        .get(input.source_hash)
        .ok_or_else(|| conflict("validation_strata_inventory_graph_mapping"))?;
    let group = mapping
        .get(original.combined_group)
        .copied()
        .filter(|index| *index < g.graph.groups.len());
    let original_group = facts.groups.get(original.combined_group);
    if group.is_none()
        || original_group.is_none_or(|g| g.original_group_id != row.original_group_id)
        || facts.rows.len() != input.rows.len()
        || mapping.len() != facts.groups.len()
        || original.ordinal != row.ordinal
        || original.sample_id != candidate.sample_id
        || original.snapshot_id != candidate.snapshot_id
        || Purpose::from_stage(original.isolation.stage) != row.purpose
        || original.isolation.partition_eligible != row.partition_eligible
        || original.isolation.interval.population_member != candidate.population_member
    {
        return Err(conflict("validation_strata_inventory_graph_row_binding").into());
    }
    let local = g.scopes.source_test_representatives[source_index]
        .get(row.ordinal)
        .ok_or_else(|| conflict("validation_strata_inventory_local_representative"))?;
    let main = g.scopes.main_representatives[source_index]
        .get(row.ordinal)
        .ok_or_else(|| conflict("validation_strata_inventory_main_representative"))?;
    let test = row.purpose == Purpose::TestEvaluation;
    if local.is_some() != test || main.is_some() != (test && is_main) {
        return Err(conflict("validation_strata_inventory_representative_stage").into());
    }
    Ok((
        group,
        *local == Some(row.ordinal),
        *main
            == Some(ValidationDependencyRowReference {
                source_index,
                ordinal: row.ordinal,
            }),
    ))
}
