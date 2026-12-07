#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
mkdir -p .local
if [[ -e .local/compose.env ]]; then
  echo '.local/compose.env already exists; retained.'
  exit 0
fi
owner_password="$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')"
app_password="$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')"
printf 'DX_DB_OWNER_PASSWORD=%s\nDX_DB_APP_PASSWORD=%s\n' "$owner_password" "$app_password" > .local/compose.env
echo 'Created .local/compose.env (mode 600); existing .env was not modified.'
