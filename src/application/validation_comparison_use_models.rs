use super::*;
impl<'a> Collector<'a> {
    pub(super) fn models(
        &mut self,
        index: usize,
        source: &'a ValidationPriorComparisonModels,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        use ValidationComparisonUsePhase as Phase;
        for (&baseline, model) in source.models() {
            tick(&mut self.output.visits, 1, check)?;
            let ValidationPriorModel::Published {
                receipt,
                evidence: body,
                ..
            } = model
            else {
                continue;
            };
            let evidence = |phase, stage, penalty| {
                Evidence::new(
                    index,
                    source,
                    phase,
                    Some(stage),
                    0..source.original().rows().len(),
                )
                .published(receipt)
                .model(baseline, penalty)
            };
            match body.as_ref() {
                ValidationPublishedModelEvidence::B0 {
                    training_state,
                    training_pool,
                    historical,
                } => {
                    if baseline != ResearchBaseline::B0 {
                        return Err(conflict("validation_comparison_use_model").into());
                    }
                    self.add(
                        source,
                        evidence(Phase::HistoricalControl, ResearchStage::Train, None),
                        Plan::new(
                            Selection::Eligible,
                            ValidationComparisonUseOutcome::HistoricalControl {
                                training_state: *training_state,
                                historical,
                            },
                        )
                        .counts(training_pool.len(), training_pool.len()),
                        check,
                    )?;
                }
                ValidationPublishedModelEvidence::Linear {
                    candidates, tuning, ..
                } => {
                    if baseline == ResearchBaseline::B0 {
                        return Err(conflict("validation_comparison_use_model").into());
                    }
                    match (candidates.as_ref(), tuning.as_ref()) {
                        (
                            ValidationCandidateEvidence::Calculated { training, fits, .. },
                            ValidationTuningEvidence::Calculated { selection },
                        ) => {
                            if fits.len() != selection.losses().len() {
                                return Err(conflict("validation_comparison_use_candidates").into());
                            }
                            for fit in fits {
                                self.add(
                                    source,
                                    evidence(
                                        Phase::CandidateFit,
                                        ResearchStage::Train,
                                        Some(&fit.penalty),
                                    ),
                                    rules::candidate(training, fit)?,
                                    check,
                                )?;
                            }
                            self.add(
                                source,
                                evidence(Phase::TuningInputs, ResearchStage::Tune, None),
                                rules::tuning_inputs(selection)?,
                                check,
                            )?;
                            for (fit, loss) in fits.iter().zip(selection.losses()) {
                                self.add(
                                    source,
                                    evidence(
                                        Phase::CandidateScore,
                                        ResearchStage::Tune,
                                        Some(&loss.penalty),
                                    ),
                                    rules::score(selection, fit, loss)?,
                                    check,
                                )?;
                            }
                        }
                        (
                            ValidationCandidateEvidence::NumericalFailure { failure },
                            ValidationTuningEvidence::CandidateNumericalFailure { failure: other },
                        ) => {
                            if failure != other {
                                return Err(
                                    conflict("validation_comparison_use_predecessor").into()
                                );
                            }
                            for (phase, stage) in [
                                (Phase::CandidatePreparation, ResearchStage::Train),
                                (Phase::TuningInputs, ResearchStage::Tune),
                            ] {
                                self.add(source,evidence(phase,stage,None),Plan::new(Selection::None,ValidationComparisonUseOutcome::CandidatePredecessorFailure{failure}),check)?;
                            }
                        }
                        _ => return Err(conflict("validation_comparison_use_model").into()),
                    }
                }
            }
        }
        Ok(())
    }
}
