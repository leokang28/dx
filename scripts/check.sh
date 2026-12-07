#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
bash -n scripts/assess-day.sh
bash -n scripts/link-report.sh
bash -n scripts/member-report.sh
bash -n scripts/explanation-report.sh
bash -n scripts/role-report.sh
bash -n scripts/episode-report.sh
bash -n scripts/state-report.sh
bash -n scripts/outcome-report.sh
bash -n scripts/history-report.sh
bash -n scripts/research-report.sh
bash -n scripts/comparison-report.sh
bash scripts/test-report-summary.sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
bash scripts/test-db.sh
