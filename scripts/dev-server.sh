#!/usr/bin/env bash
# Runs a local Library server for development: Postgres in a container, migrations, then the server with
# development sign-in on. Keys are generated once into .dev/ (gitignored) and reused. Dev only.
set -euo pipefail
cd "$(dirname "$0")/.."
H="127.0.0.1:5433"
mkdir -p .dev/objects
if [ ! -f .dev/server.env ]; then
  {
    echo "LIBRARY_MASTER_KEYS=1:$(head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')"
    echo "LIBRARY_TOKEN_SEED=$(head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')"
  } > .dev/server.env
  chmod 600 .dev/server.env
fi
set -a; . ./.dev/server.env; set +a
# Postgres up, roles present, database migrated (created on first run).
docker compose -f deploy/dev/compose.yml up -d >/dev/null
bash scripts/wait-pg.sh
ADMIN="postgres://postgres:postgres@$H/postgres"
psql "$ADMIN" -v ON_ERROR_STOP=1 -q -f deploy/roles.sql
psql "$ADMIN" -tAc "SELECT 1 FROM pg_database WHERE datname = 'library'" | grep -q 1 || psql "$ADMIN" -q -c 'CREATE DATABASE library OWNER library_owner'
sqlx migrate run --source migrations --database-url "postgres://library_owner:owner_dev_pw@$H/library" >/dev/null
export DATABASE_URL_APP="postgres://app_rw:app_dev_pw@$H/library"
export DATABASE_URL_AUTH="postgres://app_auth:auth_dev_pw@$H/library"
export DATABASE_URL_SEQUENCER="postgres://app_sequencer:sequencer_dev_pw@$H/library"
export DATABASE_URL_VAULT="postgres://app_vault:vault_dev_pw@$H/library"
export DATABASE_URL_INGEST="postgres://app_ingest:ingest_dev_pw@$H/library"
export DATABASE_URL_RELAY="postgres://app_relay:relay_dev_pw@$H/library"
export DATABASE_URL_DEV_ADMIN="postgres://postgres:postgres@$H/library"
export LIBRARY_OBJECT_DIR="$PWD/.dev/objects"
export LIBRARY_DEV_SIGNIN=1
export LIBRARY_LISTEN="${LIBRARY_LISTEN:-127.0.0.1:8080}"
export RUST_LOG="${RUST_LOG:-info}"
echo "Library dev server on http://$LIBRARY_LISTEN (development sign-in is on)"
exec cargo run -q -p library-server
