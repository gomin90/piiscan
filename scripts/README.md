# Scripts

## `db-test-env.sh` — DB test environment

Manages the ephemeral PostgreSQL and MySQL containers used by integration
tests. The compose file lives at the repository root (`docker-compose.yml`)
and the script resolves it from its own location, so it works from any
directory.

### Commands

```bash
scripts/db-test-env.sh up      # start containers and wait until healthy
scripts/db-test-env.sh status  # show container status
scripts/db-test-env.sh down    # stop and remove containers and volumes
```

### Connection URLs printed on `up`

| Database | URL |
| --- | --- |
| PostgreSQL | `postgres://piiscan:piiscan_test_pw@127.0.0.1:55432/piiscan_test` |
| MySQL | `mysql://piiscan:piiscan_test_pw@127.0.0.1:53306/piiscan_test` |

### Running tests

```bash
scripts/db-test-env.sh up
PIISCAN_TEST_PG_URL=postgres://piiscan:piiscan_test_pw@127.0.0.1:55432/piiscan_test \
PIISCAN_TEST_MYSQL_URL=mysql://piiscan:piiscan_test_pw@127.0.0.1:53306/piiscan_test \
cargo test -p piiscan-core --test db_integration -- --nocapture
scripts/db-test-env.sh down
```

Without those environment variables the integration tests print a skip notice and
pass; the rest of `cargo test --workspace` always runs against SQLite fixtures.

### Requirements

- Docker must be installed and running.
- Uses the Docker Compose v2 plugin (`docker compose`, not `docker-compose`).
- The `postgres:16-alpine` and `mysql:8.4` images must be pulled on first use;
  `docker compose up -d --wait` will pull them automatically if needed.

The services are intentionally ephemeral for tests: credentials are test-only
and `down -v` removes any volumes.

## `bench/gen-sqlite.py` — synthetic SQLite fixture generator

Python 3.9+ standard library only. Creates a deterministic synthetic `records`
table (no real PII) with WAL enabled:

```bash
python3 scripts/bench/gen-sqlite.py \
  --rows 1000000 --out /tmp/piiscan-bench.db --dirty-ratio 0.01 --seed 0 --force
```

It prints a single JSON object with `path`, `rows`, `dirty_rows`,
`dirty_ratio`, `file_bytes`, `elapsed_seconds`, `schema`, and `columns`.

## `bench/run-bench.py` — measured SQLite scan benchmark harness

Runs `piiscan-cli` against generated fixtures and records only actual
measurements (wall time, CLI `summary.duration_ms`, peak RSS via
`/usr/bin/time`, sidecar size, row/finding counts). Stdout is a single JSON
report; diagnostics go to stderr only with `--verbose`.

```bash
cargo build --release -p piiscan-cli
python3 scripts/bench/run-bench.py \
  --cli target/release/piiscan-cli \
  --work-dir /tmp/piiscan-bench-work \
  --rows 1000000 --rows 10000000 \
  --modes full,meta --dirty-ratio 0.01 --repeats 1 \
  --output /tmp/piiscan-bench-report.json
```

Use `--reuse` to reuse existing fixture files named
`<work-dir>/sqlite-<rows>-dirty<ratio>.db` instead of regenerating them.
Without `--reuse` the harness regenerates with `--force` and records the
generator's own JSON report. See the script docstring and `--help` for the
full report schema (`schema_version: 1`), timeout handling, and exit codes.

See `docs/PERFORMANCE-BENCHMARK.md` for measured results, methodology, and
limitations.

## Connection secrets, TLS, and run retention

The CLI never writes a password to `connections.json`. Use an environment
variable (default `PIISCAN_DB_PASSWORD`, or a connection-specific `password_env`)
or inject one line through stdin for an invocation:

```bash
export PIISCAN_DB_PASSWORD='...'
piiscan-cli conn add --name pg --kind postgres --host db.internal \
  --user scanner --database app --password-env PIISCAN_DB_PASSWORD \
  --ssl-mode verify-full --ssl-root-cert /abs/path/ca.pem
printf '%s\n' '...' | piiscan-cli conn test pg --password-stdin
piiscan-cli scan --conn pg --password-stdin
```

`--password` remains accepted for compatibility but is runtime-only and is not
persisted. PostgreSQL/MySQL TLS certificate paths are connection metadata;
piiscan stores only those paths, and the sqlx TLS driver reads the certificate
and private-key files when establishing a connection.

Persisted runs can be inspected and cleaned with:

```bash
piiscan-cli runs list
piiscan-cli runs delete <run_id>
piiscan-cli runs prune
```

`runs prune` reads `sidecar_retention_days`, `sidecar_max_runs`, and
`sidecar_max_bytes` from `settings.json`; zero disables that dimension. A
missing file uses defaults, but malformed or unreadable settings make the
prune command fail without deleting sidecars. `runs list` also reports lock
and filesystem errors rather than returning a silently incomplete page.
Active scans and exports hold `runs/.locks/<run_id>.lock`; prune/delete leaves
locked runs untouched. Lock files contain no credentials and are retained as
stable lock inodes. Shared leases protect files from unlinking, but a live
export is not a SQLite snapshot: for a consistent report, wait until the scan
is terminal.
