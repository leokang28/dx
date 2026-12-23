//! Embedded Web UI HTML/CSS/JS assets served with pre-compressed plain + gzip bytes.
use crate::infrastructure::cache::{CachedHttpBody, accepts_gzip};
use axum::{body::Bytes, http::HeaderMap, response::Response};
use std::sync::OnceLock;

const INDEX_HTML: &str = include_str!("../../web/index.html");
const STYLES_CSS_PARTS: &[(&str, &str)] = &[
    (
        "01-base-topbar.css",
        include_str!("../../web/css/01-base-topbar.css"),
    ),
    (
        "02-cockpit-chrome.css",
        include_str!("../../web/css/02-cockpit-chrome.css"),
    ),
    (
        "03-pane-b-news.css",
        include_str!("../../web/css/03-pane-b-news.css"),
    ),
    (
        "04-sentiment-pane-c.css",
        include_str!("../../web/css/04-sentiment-pane-c.css"),
    ),
    (
        "05-modal-rotation.css",
        include_str!("../../web/css/05-modal-rotation.css"),
    ),
    (
        "06-xray-scorecard.css",
        include_str!("../../web/css/06-xray-scorecard.css"),
    ),
    (
        "07-watchlist.css",
        include_str!("../../web/css/07-watchlist.css"),
    ),
    ("08-audit.css", include_str!("../../web/css/08-audit.css")),
    (
        "09-extensions-ai.css",
        include_str!("../../web/css/09-extensions-ai.css"),
    ),
];
const APP_JS_PARTS: &[(&str, &str)] = &[
    ("core_state.js", include_str!("../../web/js/core_state.js")),
    (
        "core_prefs_helpers.js",
        include_str!("../../web/js/core_prefs_helpers.js"),
    ),
    (
        "core_ai_nav.js",
        include_str!("../../web/js/core_ai_nav.js"),
    ),
    (
        "daily_overview.js",
        include_str!("../../web/js/daily_overview.js"),
    ),
    (
        "daily_pane_a.js",
        include_str!("../../web/js/daily_pane_a.js"),
    ),
    (
        "daily_drilldown.js",
        include_str!("../../web/js/daily_drilldown.js"),
    ),
    (
        "daily_news_stocks.js",
        include_str!("../../web/js/daily_news_stocks.js"),
    ),
    (
        "daily_stock_table.js",
        include_str!("../../web/js/daily_stock_table.js"),
    ),
    (
        "daily_custom_cols.js",
        include_str!("../../web/js/daily_custom_cols.js"),
    ),
    (
        "watchlist_board.js",
        include_str!("../../web/js/watchlist_board.js"),
    ),
    (
        "watchlist_modal.js",
        include_str!("../../web/js/watchlist_modal.js"),
    ),
    (
        "sentiment_cycle.js",
        include_str!("../../web/js/sentiment_cycle.js"),
    ),
    (
        "sentiment_tables.js",
        include_str!("../../web/js/sentiment_tables.js"),
    ),
    (
        "rotation_timelines.js",
        include_str!("../../web/js/rotation_timelines.js"),
    ),
    (
        "rotation_matrix.js",
        include_str!("../../web/js/rotation_matrix.js"),
    ),
    ("xray_view.js", include_str!("../../web/js/xray_view.js")),
    ("xray_kline.js", include_str!("../../web/js/xray_kline.js")),
    (
        "scorecard_view.js",
        include_str!("../../web/js/scorecard_view.js"),
    ),
    ("events.js", include_str!("../../web/js/events.js")),
    (
        "audit_report.js",
        include_str!("../../web/js/audit_report.js"),
    ),
    (
        "audit_hitl_boot.js",
        include_str!("../../web/js/audit_hitl_boot.js"),
    ),
];

fn cached_index_html() -> &'static CachedHttpBody {
    static ASSET: OnceLock<CachedHttpBody> = OnceLock::new();
    ASSET.get_or_init(|| CachedHttpBody::from_bytes(Bytes::from_static(INDEX_HTML.as_bytes())))
}

fn cached_styles_css() -> &'static CachedHttpBody {
    static ASSET: OnceLock<CachedHttpBody> = OnceLock::new();
    ASSET.get_or_init(|| {
        let mut out = String::with_capacity(96_000);
        for (name, body) in STYLES_CSS_PARTS {
            out.push_str("/* ---- ");
            out.push_str(name);
            out.push_str(" ---- */\n");
            out.push_str(body);
            if !body.ends_with('\n') {
                out.push('\n');
            }
        }
        CachedHttpBody::from_bytes(Bytes::from(out))
    })
}

fn cached_app_js() -> &'static CachedHttpBody {
    static ASSET: OnceLock<CachedHttpBody> = OnceLock::new();
    ASSET.get_or_init(|| {
        let mut out = String::with_capacity(260_000);
        out.push_str("\"use strict\";\n(() => {\n");
        for (name, body) in APP_JS_PARTS {
            out.push_str("// ---- ");
            out.push_str(name);
            out.push_str(" ----\n");
            out.push_str(body);
            if !body.ends_with('\n') {
                out.push('\n');
            }
        }
        out.push_str("})();\n");
        CachedHttpBody::from_bytes(Bytes::from(out))
    })
}

pub(super) async fn index_html(headers: HeaderMap) -> Response {
    cached_index_html().into_response("text/html; charset=utf-8", accepts_gzip(&headers))
}

pub(super) async fn styles_css(headers: HeaderMap) -> Response {
    cached_styles_css().into_response("text/css; charset=utf-8", accepts_gzip(&headers))
}

pub(super) async fn app_js(headers: HeaderMap) -> Response {
    cached_app_js().into_response(
        "application/javascript; charset=utf-8",
        accepts_gzip(&headers),
    )
}
