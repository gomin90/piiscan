#!/usr/bin/env bash
# Manage the ephemeral PostgreSQL/MySQL test database environment.
#
# Usage:
#   scripts/db-test-env.sh up      Start the DB containers and wait until healthy
#   scripts/db-test-env.sh down    Stop and remove the containers and volumes
#   scripts/db-test-env.sh status  Show container status
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
COMPOSE_FILE="$REPO_ROOT/docker-compose.yml"

PG_URL="postgres://piiscan:piiscan_test_pw@127.0.0.1:55432/piiscan_test"
MYSQL_URL="mysql://piiscan:piiscan_test_pw@127.0.0.1:53306/piiscan_test"

usage() {
  cat <<EOF
Usage: $(basename "$0") <command>

Commands:
  up      Start PostgreSQL and MySQL test containers (docker compose up -d --wait)
  down    Stop and remove containers and volumes (docker compose down -v)
  status  Show container status (docker compose ps)
EOF
}

cmd="${1:-}"

case "$cmd" in
  up)
    docker compose -f "$COMPOSE_FILE" up -d --wait
    echo "Test databases are ready."
    echo "PostgreSQL URL: $PG_URL"
    echo "MySQL URL:      $MYSQL_URL"
    echo "Run tests with:"
    echo "  PIISCAN_TEST_PG_URL=$PG_URL PIISCAN_TEST_MYSQL_URL=$MYSQL_URL cargo test"
    ;;
  down)
    docker compose -f "$COMPOSE_FILE" down -v
    ;;
  status)
    docker compose -f "$COMPOSE_FILE" ps
    ;;
  "")
    usage
    exit 2
    ;;
  *)
    echo "Unknown subcommand: $cmd" >&2
    usage
    exit 2
    ;;
esac
