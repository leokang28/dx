//! DX Post-Close Review Terminal HTTP `/api/v2/*` routes & embedded Web UI assets.
mod ai_handlers;
mod assets;
mod brief_handlers;

pub(crate) use brief_handlers::load_or_build_daily_brief_body;

use self::{
    ai_handlers::{
        audit_charter_ledger, get_openapi_spec, get_system_capabilities, get_system_config_schema,
        get_system_policy, issue_ai_ledger_confirm_token, search_similar_news,
        stream_ai_brief_commentary, stream_ai_ledger_coach,
    },
    assets::{app_js, index_html, styles_css},
    brief_handlers::{
        get_daily_brief, get_daily_brief_compact, get_daily_brief_markdown, get_mainline_rotation,
        get_signal_scorecard, get_stock_xray, list_daily_briefs, search_stocks,
    },
};
use crate::infrastructure::store::PgStore;
use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{get, post},
};

pub(super) fn routes() -> Router<PgStore> {
    Router::new()
        .route("/", get(index_html))
        .route("/assets/styles.css", get(styles_css))
        .route("/assets/app.js", get(app_js))
        .route("/api/v2/openapi.json", get(get_openapi_spec))
        .route("/api/v2/system/capabilities", get(get_system_capabilities))
        .route("/api/v2/system/policy", get(get_system_policy))
        .route(
            "/api/v2/system/config-schema",
            get(get_system_config_schema),
        )
        .route("/api/v2/daily-brief/list", get(list_daily_briefs))
        .route("/api/v2/daily-brief/rotation", get(get_mainline_rotation))
        .route("/api/v2/daily-brief/scorecard", get(get_signal_scorecard))
        .route("/api/v2/daily-brief/latest", get(get_daily_brief))
        .route("/api/v2/daily-brief/compact", get(get_daily_brief_compact))
        .route(
            "/api/v2/daily-brief/markdown",
            get(get_daily_brief_markdown),
        )
        .route("/api/v2/stocks/search", get(search_stocks))
        .route("/api/v2/stocks/{symbol}/xray", get(get_stock_xray))
        .route("/api/v2/rag/similar-news", post(search_similar_news))
        .route(
            "/api/v2/charter/audit-ledger",
            post(audit_charter_ledger).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route(
            "/api/v2/ai/brief-commentary",
            post(stream_ai_brief_commentary),
        )
        .route(
            "/api/v2/ai/ledger-coach/confirm-token",
            post(issue_ai_ledger_confirm_token),
        )
        .route("/api/v2/ai/ledger-coach", post(stream_ai_ledger_coach))
}
