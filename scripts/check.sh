#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
for js in src/web/js/*.js; do
  node --check "$js"
done
node -e '
const fs = require("fs");
const vm = require("vm");
const parts = ["core.js","daily.js","watchlist.js","sentiment.js","rotation.js","xray.js","scorecard.js","audit.js"];
const src = "\"use strict\";\n(() => {\n" + parts.map((p) => fs.readFileSync("src/web/js/" + p, "utf8")).join("\n") + "\n})();\n";
new vm.Script(src, { filename: "app.js" });
'
python3 -m py_compile scripts/sync-public-concepts.py scripts/sync-concepts-to-kp.py scripts/audit-ledger.py
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --lib
bash scripts/test-db.sh
