//! Lean PostgreSQL store wrapper & shared resource manager for DX post-close review terminal.
//!
//! Owns all process-wide shared pools, HTTP clients, bounded true-LRU caches, singleflight
//! coalescers, and versioned/TTL catalog caches so HTTP handlers never create throwaway
//! connections or repeat expensive JSONB/RDS work.
use crate::{
    api::open_gateway::OpenApiGatewayState,
    application::error::Result,
    domain::{
        ledger_audit::BriefDayContext,
        market_catalog::{ConceptMemberInfo, StoredConceptMember, merge_concept_members_lifecycle},
        policy::content_hash,
        policy_config::LoadedPolicy,
        scorecard::{ScorecardBar, ScorecardDaySummary, SignalScorecardResponse},
    },
    infrastructure::{
        ai_assistant::{AiAssistantConfig, HitlConfirmationStore},
        cache::{CachedHttpBody, LruCache, SingleFlight},
        capability_matrix::CapabilityMatrixResponse,
        daily_brief::MainlineRotationResponse,
        deploy_config::DxDeployConfig,
        knowledge_gateway::{KnowledgeGateway, NewsFeedClient},
        market_provider::{MarketReadHttpClient, MarketSqlProfile},
        notify::NotificationDispatcher,
        ports::CapabilityId,
    },
};
use chrono::{DateTime, NaiveDate, Utc};
use sqlx::PgPool;
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::Instant,
};
use uuid::Uuid;

pub(crate) type ScorecardCacheKey = (usize, String, Option<DateTime<Utc>>);
pub(crate) type ScorecardBarsCacheKey = (usize, Option<DateTime<Utc>>);
pub(crate) type ScorecardBarsMap = HashMap<String, HashMap<NaiveDate, ScorecardBar>>;
pub(crate) type RotationCacheKey = (usize, Option<NaiveDate>, Option<DateTime<Utc>>);
pub(crate) type BriefResponseCacheKey = (String, Option<String>, Option<DateTime<Utc>>);
pub(crate) type XrayCacheKey = (String, usize, Option<DateTime<Utc>>, i64);
pub(crate) type SimilarNewsCacheKey = (String, i64, usize, Option<String>);

/// Compact cached fallback metadata extracted once per immutable legacy `daily_brief` row
/// (`daily_brief_append_only` guarantees an `id` never mutates).
#[derive(Clone, Debug, Default)]
pub(crate) struct LegacyRotationBoardExtra {
    pub broken_limit_up_count: Option<usize>,
    pub broken_board_rate: Option<f64>,
    pub max_streak: Option<usize>,
    pub up_count: Option<usize>,
    pub traded_members: Option<usize>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LegacyRotationExtras {
    pub limit_down_count: Option<usize>,
    pub boards: HashMap<String, LegacyRotationBoardExtra>,
}

/// Immutable per-row scorecard summary + derived macro regime cached by `daily_brief.id`
/// so window/regime switches and incremental daily updates skip PG TOAST decompression.
#[derive(Clone, Debug)]
pub(crate) struct CachedScorecardDay {
    pub summary: ScorecardDaySummary,
    pub regime: &'static str,
}

/// Cached thematic CLS concept board + pre-indexed member lookup for <1ms stock search & X-Ray.
#[derive(Clone, Debug)]
pub(crate) struct CachedClsBoard {
    pub board_code: String,
    pub board_name: String,
    pub members: Vec<ConceptMemberInfo>,
}

#[derive(Clone, Debug)]
pub(crate) struct ClsMemberRef {
    pub board_idx: usize,
    pub member_idx: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct CachedClsCatalog {
    pub version: (i64, Option<DateTime<Utc>>),
    pub checked_at: Instant,
    pub boards: Vec<CachedClsBoard>,
    pub by_code: HashMap<String, Vec<ClsMemberRef>>,
    pub code_by_name: HashMap<String, String>,
    pub code_by_prefix6: HashMap<String, String>,
}

/// Cached full A-share `public.stock_info` catalog (~5,500 rows, ~600 KB in RAM).
#[derive(Clone, Debug)]
pub(crate) struct UpstreamStockMeta {
    pub code: String,
    pub code_upper: String,
    pub name: String,
    pub industry: String,
}

#[derive(Clone, Debug)]
pub(crate) struct CachedUpstreamStocks {
    pub loaded_at: Instant,
    pub items: Vec<UpstreamStockMeta>,
    pub by_code: HashMap<String, usize>,
    pub by_name: HashMap<String, usize>,
}

#[derive(Clone)]
pub struct PgStore {
    pub(crate) pool: PgPool,
    pub(crate) scorecard_cache: Arc<LruCache<ScorecardCacheKey, SignalScorecardResponse>>,
    pub(crate) scorecard_body_cache: Arc<LruCache<ScorecardCacheKey, CachedHttpBody>>,
    pub(crate) rotation_cache: Arc<LruCache<RotationCacheKey, MainlineRotationResponse>>,
    pub(crate) rotation_body_cache: Arc<LruCache<RotationCacheKey, CachedHttpBody>>,
    pub(crate) brief_response_cache: Arc<LruCache<BriefResponseCacheKey, CachedHttpBody>>,
    pub(crate) compact_brief_cache: Arc<LruCache<BriefResponseCacheKey, CachedHttpBody>>,
    pub(crate) markdown_cache: Arc<LruCache<String, CachedHttpBody>>,
    pub(crate) xray_body_cache: Arc<LruCache<XrayCacheKey, CachedHttpBody>>,
    pub(crate) similar_news_cache: Arc<LruCache<SimilarNewsCacheKey, CachedHttpBody>>,
    pub(crate) audit_brief_ctx_cache: Arc<LruCache<String, BriefDayContext>>,
    pub(crate) legacy_rot_meta_cache: Arc<LruCache<Uuid, LegacyRotationExtras>>,
    pub(crate) scorecard_day_cache: Arc<LruCache<Uuid, CachedScorecardDay>>,
    pub(crate) scorecard_bars_cache: Arc<LruCache<ScorecardBarsCacheKey, Arc<ScorecardBarsMap>>>,
    pub(crate) cls_board_catalog_cache: Arc<RwLock<Option<Arc<CachedClsCatalog>>>>,
    pub(crate) upstream_stock_info_cache: Arc<RwLock<Option<Arc<CachedUpstreamStocks>>>>,
    pub(crate) singleflight: Arc<SingleFlight>,
    pub(crate) market_readonly_pool: Arc<tokio::sync::Mutex<Option<PgPool>>>,
    pub(crate) news_readonly_pool: Arc<tokio::sync::Mutex<Option<PgPool>>>,
    pub(crate) news_feed_client: Option<NewsFeedClient>,
    pub(crate) knowledge_gateway: Option<KnowledgeGateway>,
    pub(crate) market_read_client: Option<MarketReadHttpClient>,
    pub(crate) market_sql_profile: MarketSqlProfile,
    pub(crate) deploy_config: Arc<DxDeployConfig>,
    pub(crate) loaded_policy: Arc<LoadedPolicy>,
    pub(crate) capability_matrix_cache: Arc<LruCache<(), CapabilityMatrixResponse>>,
    pub(crate) notification_dispatcher: NotificationDispatcher,
    pub(crate) open_api_gateway: OpenApiGatewayState,
    pub(crate) ai_config: AiAssistantConfig,
    pub(crate) hitl_store: Arc<HitlConfirmationStore>,
}

impl PgStore {
    pub fn new(pool: PgPool) -> Self {
        let deploy_config = DxDeployConfig::load(None).unwrap_or_default();
        let loaded_policy =
            LoadedPolicy::load(None).unwrap_or_else(|_| LoadedPolicy::builtin_default());
        Self::with_configs(pool, deploy_config, loaded_policy)
    }

    pub fn with_configs(
        pool: PgPool,
        deploy_config: DxDeployConfig,
        loaded_policy: LoadedPolicy,
    ) -> Self {
        let news_binding = deploy_config.binding(CapabilityId::NewsFeedWindow);
        let rag_binding = deploy_config.binding(CapabilityId::RagSimilarNews);
        let mkt_binding = deploy_config.binding(CapabilityId::MarketDaily);
        let news_feed_client = NewsFeedClient::from_binding(&news_binding);
        let knowledge_gateway = KnowledgeGateway::from_binding(&rag_binding);
        let market_read_client = MarketReadHttpClient::from_binding(&mkt_binding);
        let market_sql_profile = MarketSqlProfile::from_binding(&mkt_binding);
        let notification_dispatcher = NotificationDispatcher::from_deploy_config(&deploy_config);
        let open_api_gateway = OpenApiGatewayState::from_config(deploy_config.open_api.clone());
        let ai_config = AiAssistantConfig::from_deploy_config(&deploy_config.ai);
        let hitl_store = Arc::new(HitlConfirmationStore::default());
        Self {
            pool,
            scorecard_cache: Arc::new(LruCache::new(16)),
            scorecard_body_cache: Arc::new(LruCache::new(16)),
            rotation_cache: Arc::new(LruCache::new(32)),
            rotation_body_cache: Arc::new(LruCache::new(32)),
            brief_response_cache: Arc::new(LruCache::new(32)),
            compact_brief_cache: Arc::new(LruCache::new(64)),
            markdown_cache: Arc::new(LruCache::new(48)),
            xray_body_cache: Arc::new(LruCache::new(64)),
            similar_news_cache: Arc::new(LruCache::new(64)),
            audit_brief_ctx_cache: Arc::new(LruCache::new(128)),
            legacy_rot_meta_cache: Arc::new(LruCache::new(3000)),
            scorecard_day_cache: Arc::new(LruCache::new(3000)),
            scorecard_bars_cache: Arc::new(LruCache::new(8)),
            cls_board_catalog_cache: Arc::new(RwLock::new(None)),
            upstream_stock_info_cache: Arc::new(RwLock::new(None)),
            singleflight: Arc::new(SingleFlight::new()),
            market_readonly_pool: Arc::new(tokio::sync::Mutex::new(None)),
            news_readonly_pool: Arc::new(tokio::sync::Mutex::new(None)),
            news_feed_client,
            knowledge_gateway,
            market_read_client,
            market_sql_profile,
            deploy_config: Arc::new(deploy_config),
            loaded_policy: Arc::new(loaded_policy),
            capability_matrix_cache: Arc::new(LruCache::new(2)),
            notification_dispatcher,
            open_api_gateway,
            ai_config,
            hitl_store,
        }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub fn deploy_config(&self) -> &DxDeployConfig {
        &self.deploy_config
    }

    pub fn loaded_policy(&self) -> &LoadedPolicy {
        &self.loaded_policy
    }

    pub fn notification_dispatcher(&self) -> &NotificationDispatcher {
        &self.notification_dispatcher
    }

    pub fn open_api_gateway(&self) -> &OpenApiGatewayState {
        &self.open_api_gateway
    }

    pub fn market_sql_profile(&self) -> MarketSqlProfile {
        self.market_sql_profile
    }

    pub fn market_read_http_client(&self) -> Option<&MarketReadHttpClient> {
        self.market_read_client.as_ref()
    }

    pub fn ai_config(&self) -> &AiAssistantConfig {
        &self.ai_config
    }

    pub fn hitl_store(&self) -> &HitlConfirmationStore {
        &self.hitl_store
    }

    pub fn has_news_db_configured(&self) -> bool {
        super::source_database::resolve_source_env_file()
            .as_deref()
            .and_then(|p| super::source_database::news_options(p).ok())
            .is_some()
    }

    pub(crate) fn news_feed_client(&self) -> Option<&NewsFeedClient> {
        self.news_feed_client.as_ref()
    }

    pub(crate) fn knowledge_gateway(&self) -> Option<&KnowledgeGateway> {
        self.knowledge_gateway.as_ref()
    }

    pub(crate) fn get_cached_brief_response(
        &self,
        key: &BriefResponseCacheKey,
    ) -> Option<CachedHttpBody> {
        self.brief_response_cache.get(key)
    }

    pub(crate) fn put_cached_brief_response(
        &self,
        key: BriefResponseCacheKey,
        body: CachedHttpBody,
    ) {
        self.brief_response_cache.insert(key, body);
    }

    pub(crate) fn get_cached_compact_brief(
        &self,
        key: &BriefResponseCacheKey,
    ) -> Option<CachedHttpBody> {
        self.compact_brief_cache.get(key)
    }

    pub(crate) fn put_cached_compact_brief(
        &self,
        key: BriefResponseCacheKey,
        body: CachedHttpBody,
    ) {
        self.compact_brief_cache.insert(key, body);
    }

    /// Idempotent bi-temporal merge-upsert for a fine-grained CLS concept board & constituent list.
    /// Preserves `first_seen_at`, updates `last_seen_at`, marks dropped constituents with
    /// `removed_at = captured_at`, and counts only active members in `member_count`/`core_count`.
    pub async fn upsert_cls_concept_board(
        &self,
        board_code: &str,
        board_name: &str,
        is_thematic_concept: bool,
        members: &[ConceptMemberInfo],
        captured_at: DateTime<Utc>,
    ) -> Result<()> {
        let existing_json: Option<serde_json::Value> =
            sqlx::query_scalar("SELECT members FROM cls_concept_board WHERE board_code = $1")
                .bind(board_code)
                .fetch_optional(&self.pool)
                .await?;
        let existing_members: Vec<StoredConceptMember> = existing_json
            .and_then(|val| serde_json::from_value(val).ok())
            .unwrap_or_default();

        let merged = merge_concept_members_lifecycle(&existing_members, members, captured_at);
        let member_count = merged.iter().filter(|m| m.is_active()).count() as i32;
        let core_count = merged
            .iter()
            .filter(|m| m.is_active() && m.info.is_core)
            .count() as i32;
        let members_json = serde_json::to_value(&merged).unwrap();
        let hash = content_hash(&serde_json::json!({
            "board_code": board_code,
            "board_name": board_name,
            "is_thematic_concept": is_thematic_concept,
            "members": &merged,
        }))?;
        sqlx::query(
            "INSERT INTO cls_concept_board (
                board_code, board_name, is_thematic_concept,
                member_count, core_count, members, content_hash, captured_at, updated_at
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, clock_timestamp())
             ON CONFLICT (board_code) DO UPDATE SET
                board_name = EXCLUDED.board_name,
                is_thematic_concept = EXCLUDED.is_thematic_concept,
                member_count = EXCLUDED.member_count,
                core_count = EXCLUDED.core_count,
                members = EXCLUDED.members,
                content_hash = EXCLUDED.content_hash,
                captured_at = EXCLUDED.captured_at,
                updated_at = clock_timestamp()",
        )
        .bind(board_code)
        .bind(board_name)
        .bind(is_thematic_concept)
        .bind(member_count)
        .bind(core_count)
        .bind(members_json)
        .bind(hash)
        .bind(captured_at)
        .execute(&self.pool)
        .await?;
        // Invalidate local CLS catalog snapshot immediately so callers observe updates at once.
        if let Ok(mut guard) = self.cls_board_catalog_cache.write() {
            *guard = None;
        }
        Ok(())
    }
}
