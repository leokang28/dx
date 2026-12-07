#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
# A fresh server per invocation, then a fresh database per sqlx::test.
# No connection to existing user databases; no persistent volume.
test_name="dx-test-$(date +%s)-$$"
test_password="$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')"
cleanup() { docker rm -f "$test_name" >/dev/null 2>&1 || true; }
trap cleanup EXIT
docker run -d --rm --name "$test_name" \
  -e POSTGRES_PASSWORD="$test_password" \
  -p 127.0.0.1::5432 \
  postgres:17-alpine@sha256:e5d2edd28b1f8d40a0a6c0c9cdc545b19b56a0d5d88f94bc11a97d970d4700d0 >/dev/null
for attempt in {1..60}; do
  if docker exec "$test_name" pg_isready -h 127.0.0.1 -U postgres >/dev/null 2>&1; then break; fi
  sleep 0.25
done
docker exec "$test_name" pg_isready -h 127.0.0.1 -U postgres >/dev/null
test_port="$(docker port "$test_name" 5432/tcp | cut -d: -f2)"
export DATABASE_URL="postgres://postgres:$test_password@127.0.0.1:$test_port/postgres"
cargo test --locked "$@"
