#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
node --check src/web/app.js
python3 -m py_compile scripts/sync-public-concepts.py scripts/sync-concepts-to-kp.py
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --lib
bash scripts/test-db.sh
