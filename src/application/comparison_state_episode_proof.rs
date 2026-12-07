//! Own complete validated episode bodies so a window cannot mutate or replace them.
use super::{ResearchStateEpisodeSource, validate_episode};
use crate::{
    application::{comparison_samples::size, error::Result},
    domain::state_inputs::conflict,
};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(crate) struct PreparedStateEpisodes {
    sources: BTreeMap<Uuid, ResearchStateEpisodeSource>,
}

/// Only the owning collection can create this token; callers receive immutable access.
pub(crate) struct PreparedStateEpisodeWindow {
    sources: BTreeMap<Uuid, ResearchStateEpisodeSource>,
}
impl PreparedStateEpisodeWindow {
    pub(crate) fn sources(&self) -> &BTreeMap<Uuid, ResearchStateEpisodeSource> {
        &self.sources
    }
}

impl PreparedStateEpisodes {
    pub(crate) fn new(
        sources: BTreeMap<Uuid, ResearchStateEpisodeSource>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Self> {
        crate::domain::state_features::check_cancelled(cancelled)?;
        for (id, source) in &sources {
            if *id != source.id {
                return Err(conflict("comparison_state_sources").into());
            }
            validate_episode(source, cancelled)?;
        }
        Ok(Self { sources })
    }

    pub(crate) fn sources(&self) -> &BTreeMap<Uuid, ResearchStateEpisodeSource> {
        &self.sources
    }

    pub(crate) fn into_sources(self) -> BTreeMap<Uuid, ResearchStateEpisodeSource> {
        self.sources
    }

    pub(crate) fn with_window<T>(
        &mut self,
        ids: &BTreeSet<Uuid>,
        remaining: &mut usize,
        action: impl FnOnce(&PreparedStateEpisodeWindow) -> Result<T>,
    ) -> Result<T> {
        if ids.iter().any(|id| !self.sources.contains_key(id)) {
            return Err(conflict("comparison_state_source_subset").into());
        }
        // Bodies move without copying. Charge the same conservative split-map envelope.
        let bytes = size(
            &(BTreeMap::<Uuid, ()>::new(), BTreeMap::<Uuid, ()>::new()),
            *remaining,
        )?;
        *remaining -= bytes;
        let mut window = PreparedStateEpisodeWindow {
            sources: ids
                .iter()
                .map(|id| (*id, self.sources.remove(id).expect("all ids checked")))
                .collect(),
        };
        let result = action(&window);
        // Restore on both success and failure; the callback cannot edit any body.
        self.sources.append(&mut window.sources);
        result
    }
}
