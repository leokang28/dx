#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z "${DATABASE_URL:-}" ]]; then
  task_app_password=''
  task_pg_host='127.0.0.1'
  task_pg_port='5432'
  while IFS='=' read -r task_key task_value; do
    case "$task_key" in
      DX_DB_APP_PASSWORD) task_app_password="$task_value" ;;
      DX_PG_HOST) task_pg_host="$task_value" ;;
      DX_PG_PORT) task_pg_port="$task_value" ;;
    esac
  done < .local/compose.env
  if [[ -z "$task_app_password" ]]; then
    echo 'Expected DX_DB_APP_PASSWORD in .local/compose.env; or set DATABASE_URL explicitly.' >&2
    exit 1
  fi
  export DATABASE_URL="postgres://dx_app:$task_app_password@$task_pg_host:$task_pg_port/dx_v2"
  unset task_app_password task_value
fi
cargo build --locked --bin dx
exec target/debug/dx "$@"
