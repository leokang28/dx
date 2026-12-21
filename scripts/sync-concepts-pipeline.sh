#!/usr/bin/env bash
# P1-3 Periodic CLS Concept Catalog + Knowledge-Platform Incremental Sync Pipeline.
# Usage:
#   bash scripts/sync-concepts-pipeline.sh [--force] [--min-age-hours 12] [--kp-url http://127.0.0.1:18090]
set -euo pipefail
cd "$(dirname "$0")/.."

FORCE=0
MIN_AGE_HOURS=12
KP_URL="${DX_KNOWLEDGE_URL:-http://127.0.0.1:18090}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --force) FORCE=1; shift ;;
    --min-age-hours) MIN_AGE_HOURS="$2"; shift 2 ;;
    --kp-url) KP_URL="$2"; shift 2 ;;
    *) echo "Unknown arg: $1" >&2; exit 2 ;;
  esac
done

SNAPSHOT=".local/cls_concepts.json"
if [[ "$FORCE" -eq 0 && -f "$SNAPSHOT" ]]; then
  NOW_EPOCH=$(date +%s)
  FILE_EPOCH=$(stat -c %Y "$SNAPSHOT" 2>/dev/null || echo 0)
  AGE_HOURS=$(( (NOW_EPOCH - FILE_EPOCH) / 3600 ))
  if [[ "$AGE_HOURS" -lt "$MIN_AGE_HOURS" ]]; then
    echo "[concepts-pipeline] Snapshot is ${AGE_HOURS}h old (< ${MIN_AGE_HOURS}h); skipping (use --force to refresh)."
    exit 0
  fi
fi

python3 scripts/sync-public-concepts.py

if curl -fsS --max-time 3 "${KP_URL%/}/healthz" >/dev/null 2>&1 || curl -fsS --max-time 3 "${KP_URL%/}/health/live" >/dev/null 2>&1; then
  python3 scripts/sync-concepts-to-kp.py --kp-url "$KP_URL" --changed-only
else
  echo "[concepts-pipeline] knowledge-platform (${KP_URL}) unreachable; DB updated, skipped KP incremental sync."
fi
