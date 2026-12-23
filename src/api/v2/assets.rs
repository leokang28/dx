//! Embedded Web UI HTML/CSS/JS assets served with pre-compressed plain + gzip bytes.
use crate::infrastructure::cache::{CachedHttpBody, accepts_gzip};
use axum::{body::Bytes, http::HeaderMap, response::Response};
use std::sync::OnceLock;

const INDEX_HTML: &str = include_str!("../../web/index.html");
const STYLES_CSS: &str = include_str!("../../web/styles.css");
const APP_JS_PARTS: &[(&str, &str)] = &[
    ("core.js", include_str!("../../web/js/core.js")),
    ("daily.js", include_str!("../../web/js/daily.js")),
    ("watchlist.js", include_str!("../../web/js/watchlist.js")),
    ("sentiment.js", include_str!("../../web/js/sentiment.js")),
    ("rotation.js", include_str!("../../web/js/rotation.js")),
    ("xray.js", include_str!("../../web/js/xray.js")),
    ("scorecard.js", include_str!("../../web/js/scorecard.js")),
    ("audit.js", include_str!("../../web/js/audit.js")),
];

fn cached_index_html() -> &'static CachedHttpBody {
    static ASSET: OnceLock<CachedHttpBody> = OnceLock::new();
    ASSET.get_or_init(|| CachedHttpBody::from_bytes(Bytes::from_static(INDEX_HTML.as_bytes())))
}

fn cached_styles_css() -> &'static CachedHttpBody {
    static ASSET: OnceLock<CachedHttpBody> = OnceLock::new();
    ASSET.get_or_init(|| CachedHttpBody::from_bytes(Bytes::from_static(STYLES_CSS.as_bytes())))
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
