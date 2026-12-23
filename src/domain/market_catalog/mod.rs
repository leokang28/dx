//! Core A-share market primitives, fine-grained concept/industry catalogs,
//! and deterministic entity/keyword matchers used by post-close review,
//! async news enrichment, and single-stock X-Ray.
mod board_index;
mod entity_index;
mod sw_specs;
#[cfg(test)]
mod tests;
mod types;

pub(crate) use board_index::BoardKeywordIndex;
pub use entity_index::EntityIndex;
pub use sw_specs::official_sw_industry_specs;
pub use types::{
    CompactDailyBar, ConceptBoardDef, ConceptMemberInfo, EnrichedNewsArticle, IndexDailyBar,
    SectorTrack, SecurityMeta, StoredConceptMember, exchange_for_code, filter_active_members,
    merge_concept_members_lifecycle,
};
