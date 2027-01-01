#!/usr/bin/env python3
"""Generate a synthetic SQLite benchmark database for Stage P4 scanning tests.

All data is synthetic: emails use @example.com and phone numbers follow the
clearly fake 010-0000-0000 style. Rows are deterministic from their index,
so the same arguments always produce the same logical dataset.

Requires Python 3.9+ and the standard library only.
"""

import argparse
import json
import os
import sqlite3
import sys
import time
from datetime import datetime, timedelta

BASE_TS = datetime(2026, 1, 1, 0, 0, 0)
TS_FORMAT = "%Y-%m-%dT%H:%M:%SZ"
COLUMNS = ["id", "email", "phone", "note", "created_at"]


def parse_args(argv):
    parser = argparse.ArgumentParser(
        description="Generate a synthetic SQLite records table for benchmarking."
    )
    parser.add_argument("--rows", type=int, required=True,
                        help="number of rows to generate (positive integer)")
    parser.add_argument("--out", required=True,
                        help="output SQLite file path")
    parser.add_argument("--dirty-ratio", type=float, default=0.01,
                        help="fraction of rows with synthetic PII-shaped values (0.0..=1.0)")
    parser.add_argument("--seed", type=int, default=0,
                        help="reserved for future use; row values are index-derived")
    parser.add_argument("--force", action="store_true",
                        help="overwrite existing output (removes -wal/-shm sidecars)")
    parser.add_argument("--batch-size", type=int, default=10000,
                        help="rows per insert transaction")
    args = parser.parse_args(argv)

    if args.rows <= 0:
        parser.error("--rows must be a positive integer")
    if not 0.0 <= args.dirty_ratio <= 1.0:
        parser.error("--dirty-ratio must be in the range 0.0..=1.0")
    if args.batch_size <= 0:
        parser.error("--batch-size must be a positive integer")
    return args


def created_at(row_index):
    return (BASE_TS + timedelta(minutes=row_index)).strftime(TS_FORMAT)


def synthetic_phone(row_index):
    return "010-%04d-%04d" % (1000 + row_index % 9000,
                              2000 + (row_index // 9000) % 8000)


def is_dirty(row_index, dirty_mod):
    # Dirty when (i % 1000) < round(dirty_ratio * 1000); fully deterministic.
    return row_index % 1000 < dirty_mod


def count_dirty(rows, dirty_mod):
    return (rows // 1000) * dirty_mod + min(rows % 1000, dirty_mod)


def remove_existing(out_path):
    for suffix in ("", "-wal", "-shm"):
        path = out_path + suffix
        if os.path.exists(path):
            os.remove(path)


def build_database(out_path, rows, dirty_mod, batch_size):
    conn = sqlite3.connect(out_path)
    try:
        conn.execute("PRAGMA journal_mode=WAL")
        conn.execute("PRAGMA synchronous=NORMAL")
        conn.execute(
            """CREATE TABLE records (
                   id INTEGER PRIMARY KEY,
                   email TEXT,
                   phone TEXT,
                   note TEXT,
                   created_at TEXT
               )"""
        )
        row_index = 1
        while row_index <= rows:
            batch_end = min(row_index + batch_size - 1, rows)
            batch = []
            for idx in range(row_index, batch_end + 1):
                if is_dirty(idx, dirty_mod):
                    batch.append((
                        idx,
                        "user%d@example.com" % idx,
                        synthetic_phone(idx),
                        "synthetic record %d" % idx,
                        created_at(idx),
                    ))
                else:
                    batch.append((
                        idx,
                        None,
                        None,
                        "clean synthetic record %d" % idx,
                        created_at(idx),
                    ))
            conn.executemany(
                "INSERT INTO records (id, email, phone, note, created_at) "
                "VALUES (?, ?, ?, ?, ?)",
                batch,
            )
            conn.commit()
            row_index = batch_end + 1
        conn.execute("ANALYZE")
        conn.commit()
    finally:
        conn.close()


def main(argv=None):
    args = parse_args(sys.argv[1:] if argv is None else argv)
    out_path = os.path.abspath(args.out)

    if os.path.exists(out_path) and not args.force:
        print("error: output file already exists: %s (use --force to overwrite)"
              % out_path, file=sys.stderr)
        return 2
    if args.force:
        remove_existing(out_path)

    dirty_mod = round(args.dirty_ratio * 1000)
    dirty_rows = count_dirty(args.rows, dirty_mod)

    started = time.time()
    try:
        build_database(out_path, args.rows, dirty_mod, args.batch_size)
    except sqlite3.Error as exc:
        print("error: failed to build database: %s" % exc, file=sys.stderr)
        return 1
    elapsed = time.time() - started

    result = {
        "path": out_path,
        "rows": args.rows,
        "dirty_rows": dirty_rows,
        "dirty_ratio": args.dirty_ratio,
        "file_bytes": os.path.getsize(out_path),
        "elapsed_seconds": round(elapsed, 3),
        "schema": "records",
        "columns": COLUMNS,
    }
    print(json.dumps(result))
    return 0


if __name__ == "__main__":
    sys.exit(main())