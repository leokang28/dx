//! Consume a complete verified day; retain only what its later field projection uses.
use super::*;

#[derive(Serialize)]
pub(crate) struct ComparisonStateProjection {
    version: String,
    original: ResearchReadContext,
    ordinal: usize,
    candidate_day_hash: String,
    context: ComparisonFeatureContext,
    candidates: Vec<ComparisonStateCandidate>,
    schema: ComparisonStateSchema,
    selected: Vec<(Uuid, String)>,
    proofs: StateSourceProofs,
    /// The complete original day's digest, computed before any body was released.
    content_hash: String,
}

impl ComparisonStateDay {
    pub(crate) fn into_projection(
        mut self,
        maximum: usize,
        check: impl Fn() -> Result<()>,
    ) -> Result<ComparisonStateProjection> {
        check()?;
        // Reserve the temporary empty-vector envelopes before moving the two bodies.
        size(&(&self, Vec::<()>::new(), Vec::<()>::new()), maximum)?;
        let runs = std::mem::take(&mut self.material.inputs.inventory.runs);
        let selected = std::mem::take(&mut self.material.inputs.inventory.selected);
        let Self {
            version,
            original,
            ordinal,
            candidate_day_hash,
            context,
            candidates,
            schema,
            material,
            evidence,
            proofs,
            content_hash,
        } = self;
        // These complete bodies have served their root/projection/qualification checks.
        // Their actual ownership ends before the compact selection starts to grow.
        drop((version, material, evidence));
        let mut result = ComparisonStateProjection {
            version: "comparison-state-projection-v1".into(),
            original,
            ordinal,
            candidate_day_hash,
            context,
            candidates,
            schema,
            selected: vec![],
            proofs,
            content_hash,
        };
        let mut held = size(&(&result, &runs, &selected), maximum)?;
        for mut run in runs {
            check()?;
            let run_bytes = size(&run, maximum)?;
            let keep = selected.iter().any(|s| s.receipt.child_id == run.id);
            let next = if keep {
                // Keep the original selection, including duplicates of an episode;
                // the existing per-candidate duplicate rule still applies later.
                let entry_bytes = size(&(run.id, &run.request.episode_id), maximum - held)?;
                held.checked_sub(run_bytes)
                    .and_then(|n| n.checked_add(entry_bytes + 1))
            } else {
                held.checked_sub(run_bytes)
            }
            .filter(|n| *n <= maximum)
            .ok_or_else(|| super::super::history_inputs::capacity("comparison_state_projection"))?;
            let entry = keep.then(|| (run.id, std::mem::take(&mut run.request.episode_id)));
            drop(run);
            // Release accounting only after destroying the original body. Leaving
            // old array commas charged makes this incremental bound conservative.
            held = next;
            if let Some(entry) = entry {
                result.selected.push(entry);
            }
        }
        // Independently check the complete surviving encoding against the incremental
        // bound before releasing the original selection receipts.
        size(&(&result, Vec::<()>::new(), &selected), held)?;
        drop(selected);
        check()?;
        size(&result, maximum)?;
        Ok(result)
    }
}

impl ComparisonStateProjection {
    pub(crate) fn original(&self) -> &ResearchReadContext {
        &self.original
    }
    pub(crate) fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub(crate) fn candidate_day_hash(&self) -> &str {
        &self.candidate_day_hash
    }
    pub(crate) fn candidates(&self) -> &[ComparisonStateCandidate] {
        &self.candidates
    }
    pub(crate) fn sources(&self) -> &BTreeMap<String, ComparisonSourceReference> {
        &self.proofs.sources
    }
    pub(crate) fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub(crate) fn features(&self, sample_id: &str) -> Result<ComparisonStateFeatures> {
        let candidate = self
            .candidates
            .iter()
            .find(|c| c.sample_id == sample_id)
            .ok_or_else(|| conflict("comparison_state_candidate"))?;
        project_features(
            &self.context,
            &self.schema,
            &self.proofs,
            candidate,
            self.selected
                .iter()
                .filter(|(_, episode)| episode == &candidate.snapshot.episode_id)
                .map(|(id, _)| *id),
        )
    }
}
