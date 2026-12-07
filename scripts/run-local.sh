#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
# Source endpoints may be host-loopback tunnels. Run the Rust reader on the
# host; do not reinterpret 127.0.0.1 inside a container or expose another port.
if [[ -z "${DATABASE_URL:-}" ]]; then
  task_app_password=''
  while IFS='=' read -r task_key task_value; do
    if [[ "$task_key" == DX_DB_APP_PASSWORD ]]; then task_app_password="$task_value"; fi
  done < .local/compose.env
  if [[ ! "$task_app_password" =~ ^[0-9a-f]{48}$ ]]; then
    echo 'Expected generated local app credentials; supply DATABASE_URL explicitly for a custom deployment.' >&2
    exit 1
  fi
  task_db_container=$(docker compose --env-file .local/compose.env ps -q postgres)
  task_db_address=$(docker inspect --format '{{(index .NetworkSettings.Networks "dx-v2_default").IPAddress}}' "$task_db_container")
  if [[ -z "$task_db_address" ]]; then echo 'Local PostgreSQL container is not running.' >&2; exit 1; fi
  export DATABASE_URL="postgres://dx_app:$task_app_password@$task_db_address:5432/dx_v2"
  unset task_app_password task_value
fi
cargo build --locked --bin dx
exec target/debug/dx "$@"
