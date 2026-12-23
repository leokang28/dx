#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
for js in src/web/js/*.js; do
  node --check "$js"
done
node -e '
const fs = require("fs");
const vm = require("vm");
const parts = [
  "core_state.js",
  "core_prefs_helpers.js",
  "core_ai_nav.js",
  "daily_overview.js",
  "daily_pane_a.js",
  "daily_drilldown.js",
  "daily_news_stocks.js",
  "daily_stock_table.js",
  "daily_custom_cols.js",
  "watchlist_board.js",
  "watchlist_modal.js",
  "sentiment_cycle.js",
  "sentiment_tables.js",
  "rotation_timelines.js",
  "rotation_matrix.js",
  "xray_view.js",
  "xray_kline.js",
  "scorecard_view.js",
  "events.js",
  "audit_report.js",
  "audit_hitl_boot.js",
];
const src = "\"use strict\";\n(() => {\n" + parts.map((p) => fs.readFileSync("src/web/js/" + p, "utf8")).join("\n") + "\n})();\n";
new vm.Script(src, { filename: "app.js" });
'
python3 -m py_compile scripts/sync-public-concepts.py scripts/sync-concepts-to-kp.py scripts/audit-ledger.py
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --lib
bash scripts/test-db.sh
