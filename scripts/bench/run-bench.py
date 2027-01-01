#!/usr/bin/env python3
"""Stage P4 benchmark harness for piiscan.

Generates synthetic SQLite datasets via scripts/bench/gen-sqlite.py and runs
measured `piiscan-cli` scans (full/meta modes, N repeats). Only actual
measurements are reported:

  - wall-clock seconds around each scan subprocess (time.monotonic; when
    /usr/bin/time is used, the wall includes the tiny /usr/bin/time wrapper)
  - CLI-reported summary.duration_ms (taken verbatim from the scan JSON)
  - peak RSS via /usr/bin/time: macOS `-l` prints "maximum resident set size"
    in BYTES; Linux `-v` prints "Maximum resident set size (kbytes)" in KB.
    Both are normalized to bytes. If /usr/bin/time is unavailable or no
    matching line is found, peak_rss_bytes is null (never estimated).
  - sidecar sqlite size under the per-scan PIISCAN_HOME runs/ dir, located by
    run_id (stat only; sidecar contents are never read).

stdout is strictly ONE JSON report object. All progress/diagnostics go to
stderr and are off by default (--verbose enables them). No PII is read or
printed: the generated data is synthetic and only aggregate counts appear in
the report.

JSON extraction policy: the runner first parses the FULL stdout as JSON. If
that fails (e.g. the known release-CLI bug that emitted WARN lines to stdout
before the JSON object), it robustly extracts the final JSON object from
stdout using json.JSONDecoder.raw_decode over "{" candidates and records the
run with stdout_parse="extracted" plus a note; numbers are the CLI's actual
JSON output, never invented. If no parseable JSON object exists, the run is
recorded with an error including a bounded stdout/stderr preview, the loop
continues, and the final exit code is 1.

Exit codes:
  0    all datasets generated and all scan runs completed without error
  1    at least one dataset generation or scan run failed
  2    validation/setup failure (bad args, missing CLI/generator, work-dir
       or --output parent not creatable, report file not writable)
  130  interrupted by Ctrl-C (a partial report is still printed to stdout)

Report structure (schema_version 1):
  schema_version, generated_at, timestamp (ISO UTC, same value), platform,
  hostname, python_version, cli{path, sha256, version, version_error},
  work_dir, args{...effective parsed args...}, time_tool{...}, notes[],
  datasets[], summary{...}
  datasets[]: rows, dirty_ratio, db_path, db_bytes, dirty_rows,
              dirty_rows_source (only when reused: derived from the
              generator's deterministic formula, not re-measured),
              generation_seconds (gen-script-reported elapsed_seconds),
              generation_wall_seconds (harness-monotonic wall around the
              generator subprocess), generation_report (full gen JSON),
              reused, error, runs[], scan_summary{...}
  runs[]: mode, repeat, home, wall_seconds, cli_duration_ms, peak_rss_bytes,
          status, run_id, tables_total, rows_fetched, rows_sampled,
          rows_analyzed, rows_scanned, findings_total, sidecar_bytes,
          sidecar_path, sidecar_note, exit_code, stdout_parse,
          stdout_parse_note, error

Requires Python 3.9+ and the standard library only.
"""

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import signal
import subprocess
import sys
import time
from datetime import datetime, timezone

SCHEMA_VERSION = 1
VALID_MODES = ("full", "meta")
TIME_TOOL_PATH = "/usr/bin/time"
STDERR_PREVIEW_CHARS = 2000
STDOUT_PREVIEW_CHARS = 400
JSON_EXTRACT_MAX_TRIES = 50
_JSON_DECODER = json.JSONDecoder()


def utc_now_iso():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        while True:
            chunk = handle.read(1024 * 1024)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest()


def head(text, limit):
    if text is None:
        return None
    return text[:limit] if len(text) > limit else text


def tail(text, limit):
    if text is None:
        return None
    return text[-limit:] if len(text) > limit else text


def run_command(cmd, env=None, timeout=None):
    """Run cmd and return {exit_code, stdout, stderr, timed_out}.

    stdout/stderr are decoded with replacement so binary noise cannot crash
    the harness. On timeout the whole process group is killed (covers the
    /usr/bin/time wrapper and its child). On Ctrl-C the child group is killed
    and KeyboardInterrupt propagates.
    """
    popen_kwargs = {}
    if os.name == "posix":
        popen_kwargs["start_new_session"] = True
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                            env=env, **popen_kwargs)
    timed_out = False
    try:
        stdout_b, stderr_b = proc.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        timed_out = True
        _kill_group(proc)
        stdout_b, stderr_b = proc.communicate()
    except KeyboardInterrupt:
        _kill_group(proc)
        raise
    return {
        "exit_code": proc.returncode,
        "stdout": stdout_b.decode("utf-8", "replace"),
        "stderr": stderr_b.decode("utf-8", "replace"),
        "timed_out": timed_out,
    }


def _kill_group(proc):
    try:
        if os.name == "posix" and hasattr(os, "killpg"):
            os.killpg(proc.pid, signal.SIGKILL)
        else:
            proc.kill()
    except OSError:
        pass


def parse_peak_rss_bytes(stderr_text):
    """Normalize /usr/bin/time peak RSS to bytes; None when absent/unparsable."""
    if not stderr_text:
        return None
    # Linux GNU time: "Maximum resident set size (kbytes): 12345"
    match = re.search(r"maximum resident set size \(kbytes\):\s*(\d+)",
                      stderr_text, re.IGNORECASE)
    if match:
        return int(match.group(1)) * 1024
    # macOS time -l: "   1179648  maximum resident set size" (bytes)
    match = re.search(r"(\d+)\s+maximum resident set size",
                      stderr_text, re.IGNORECASE)
    if match:
        return int(match.group(1))
    return None


def parse_scan_stdout(stdout_text):
    """Return (obj_or_None, parse_mode) where parse_mode is one of
    "full", "extracted", or None. Never invents data."""
    try:
        obj = json.loads(stdout_text)
        if isinstance(obj, dict):
            return obj, "full"
    except json.JSONDecodeError:
        pass
    pos = stdout_text.find("{")
    tries = 0
    while pos >= 0 and tries < JSON_EXTRACT_MAX_TRIES:
        try:
            obj, _end = _JSON_DECODER.raw_decode(stdout_text, pos)
            if isinstance(obj, dict) and "summary" in obj:
                return obj, "extracted"
        except json.JSONDecodeError:
            pass
        pos = stdout_text.find("{", pos + 1)
        tries += 1
    return None, None


def count_dirty(rows, dirty_mod):
    """Mirror of gen-sqlite.py's deterministic dirty-row formula. Only used
    for reused databases and explicitly labeled as derived."""
    return (rows // 1000) * dirty_mod + min(rows % 1000, dirty_mod)


def remove_home_under(work_dir, home):
    """Remove a per-scan home dir, refusing paths outside work_dir."""
    real_work = os.path.realpath(work_dir)
    real_home = os.path.realpath(home)
    if real_home == real_work or not real_home.startswith(real_work + os.sep):
        raise RuntimeError(
            "refusing to remove path outside work dir: %s" % home)
    if os.path.isdir(real_home):
        shutil.rmtree(real_home)


def locate_sidecar(home, run_id):
    """Stat-only lookup of the run sidecar under <home>/runs.

    Returns (path_or_None, bytes_or_None, note_or_None). Contents never read.
    """
    runs_dir = os.path.join(home, "runs")
    if not os.path.isdir(runs_dir):
        return None, None, "runs/ directory not found under PIISCAN_HOME"
    if run_id:
        expected = os.path.join(runs_dir, run_id + ".sqlite")
        if os.path.isfile(expected):
            return expected, os.path.getsize(expected), None
    found = []
    for root, _dirs, files in os.walk(runs_dir):
        for name in files:
            if name.endswith(".sqlite"):
                found.append(os.path.join(root, name))
    if found:
        found.sort(key=lambda p: os.path.getmtime(p), reverse=True)
        path = found[0]
        note = ("sidecar located via fallback scan (expected runs/<run_id>.sqlite); "
                "%d sqlite file(s) found under runs/" % len(found))
        return path, os.path.getsize(path), note
    return None, None, "no sqlite file found under runs/"


def get_cli_version(cli_abs):
    result = run_command([cli_abs, "--version"])
    if result["exit_code"] == 0:
        lines = [line for line in result["stdout"].splitlines() if line.strip()]
        return (lines[0].strip() if lines else None), None
    return None, {
        "exit_code": result["exit_code"],
        "stderr_tail": tail(result["stderr"], 500),
    }


def build_parser():
    parser = argparse.ArgumentParser(
        description=("Benchmark harness: generate synthetic SQLite DBs and run "
                     "measured piiscan-cli scans. Prints exactly one JSON "
                     "report object on stdout; progress goes to stderr only "
                     "with --verbose."),
        epilog=("Exit codes: 0 ok; 1 dataset/scan failure; 2 setup or "
                "validation error; 130 interrupted."),
    )
    parser.add_argument("--cli", default="target/release/piiscan-cli",
                        help="path to the piiscan-cli binary (default: %(default)s)")
    parser.add_argument("--work-dir", required=True,
                        help="persistent directory for generated DBs and "
                             "per-scan PIISCAN_HOME dirs (created if missing)")
    parser.add_argument("--rows", action="append", required=True, metavar="N",
                        help="row counts to benchmark; repeatable and "
                             "comma-separated values allowed, e.g. "
                             "--rows 1000000 --rows 10000000")
    parser.add_argument("--modes", default="full",
                        help="comma-separated scan modes from {full,meta} "
                             "(default: %(default)s)")
    parser.add_argument("--dirty-ratio", type=float, default=0.01,
                        help="fraction of rows with synthetic PII-shaped "
                             "values, 0.0..=1.0 (default: %(default)s)")
    parser.add_argument("--seed", type=int, default=0,
                        help="passed through to gen-sqlite.py (default: %(default)s)")
    parser.add_argument("--gen-script", default="scripts/bench/gen-sqlite.py",
                        help="generator script path (default: %(default)s)")
    parser.add_argument("--reuse", action="store_true",
                        help="reuse an existing generated DB "
                             "(<work-dir>/sqlite-<rows>-dirty<ratio>.db) instead "
                             "of regenerating; without --reuse the DB is "
                             "regenerated with --force so results are fresh")
    parser.add_argument("--repeats", type=int, default=1,
                        help="scan repeats per dataset, each with a fresh "
                             "PIISCAN_HOME (default: %(default)s)")
    parser.add_argument("--timeout-sec", type=float, default=None,
                        help="optional per-scan timeout in seconds; default "
                             "none (no timeout, scans may run indefinitely). "
                             "On timeout the run is recorded with a timeout "
                             "error and the process group is killed.")
    parser.add_argument("--output", default=None,
                        help="also write the JSON report to this file; the "
                             "report is always printed to stdout as well")
    parser.add_argument("--verbose", action="store_true",
                        help="emit progress diagnostics to stderr (stdout "
                             "remains the single JSON report)")
    return parser


def validate_args(parser, args):
    rows = []
    for value in args.rows:
        for part in str(value).split(","):
            part = part.strip()
            if not part:
                continue
            try:
                n = int(part)
            except ValueError:
                parser.error("--rows must be integers, got %r" % part)
            if n <= 0:
                parser.error("--rows must be a positive integer, got %d" % n)
            if n not in rows:
                rows.append(n)
    if not rows:
        parser.error("--rows requires at least one positive integer")

    modes = []
    for part in args.modes.split(","):
        mode = part.strip()
        if not mode:
            continue
        if mode not in VALID_MODES:
            parser.error("--modes must be comma-separated from {full,meta}, got %r" % mode)
        if mode not in modes:
            modes.append(mode)
    if not modes:
        parser.error("--modes requires at least one of {full,meta}")

    if not 0.0 <= args.dirty_ratio <= 1.0:
        parser.error("--dirty-ratio must be in the range 0.0..=1.0")
    if args.repeats < 1:
        parser.error("--repeats must be >= 1")
    if args.timeout_sec is not None and args.timeout_sec <= 0:
        parser.error("--timeout-sec must be > 0 when provided")
    return rows, modes


def build_dataset(args, gen_abs, rows, work_dir, verbose):
    """Generate (or reuse) one dataset; never fabricates measurements."""
    ratio_tag = "%g" % args.dirty_ratio
    db_path = os.path.join(work_dir, "sqlite-%d-dirty%s.db" % (rows, ratio_tag))
    dataset = {
        "rows": rows,
        "dirty_ratio": args.dirty_ratio,
        "db_path": db_path,
        "db_bytes": None,
        "dirty_rows": None,
        "generation_seconds": None,
        "generation_wall_seconds": None,
        "generation_report": None,
        "reused": False,
        "error": None,
        "runs": [],
    }
    if args.reuse and os.path.exists(db_path):
        dataset["reused"] = True
        dataset["db_bytes"] = os.path.getsize(db_path)
        dataset["dirty_rows"] = count_dirty(rows, round(args.dirty_ratio * 1000))
        dataset["dirty_rows_source"] = ("deterministic generator formula "
                                        "(db reused, not re-measured)")
        if verbose:
            sys.stderr.write("[bench] reusing dataset rows=%d -> %s (%d bytes)\n"
                             % (rows, db_path, dataset["db_bytes"]))
        return dataset

    gen_cmd = [sys.executable, gen_abs, "--rows", str(rows), "--out", db_path,
               "--dirty-ratio", str(args.dirty_ratio), "--seed", str(args.seed),
               "--force"]
    if verbose:
        sys.stderr.write("[bench] generating dataset rows=%d dirty_ratio=%g -> %s\n"
                         % (rows, args.dirty_ratio, db_path))
    started = time.monotonic()
    result = run_command(gen_cmd, timeout=args.timeout_sec)
    dataset["generation_wall_seconds"] = round(time.monotonic() - started, 4)
    if result["timed_out"]:
        dataset["error"] = {
            "stage": "generate", "kind": "timeout",
            "message": "gen-sqlite.py timed out after %s seconds" % args.timeout_sec,
            "stderr_tail": tail(result["stderr"], STDERR_PREVIEW_CHARS),
        }
        return dataset
    if result["exit_code"] != 0:
        dataset["error"] = {
            "stage": "generate", "kind": "generator_failed",
            "message": "gen-sqlite.py exited with code %d" % result["exit_code"],
            "stderr_tail": tail(result["stderr"], STDERR_PREVIEW_CHARS),
        }
        return dataset
    try:
        gen_report = json.loads(result["stdout"])
    except json.JSONDecodeError:
        dataset["error"] = {
            "stage": "generate", "kind": "generator_json_parse_failed",
            "message": "could not parse gen-sqlite.py JSON from stdout",
            "stdout_head": head(result["stdout"], STDOUT_PREVIEW_CHARS),
            "stdout_tail": tail(result["stdout"], STDOUT_PREVIEW_CHARS),
            "stderr_tail": tail(result["stderr"], STDERR_PREVIEW_CHARS),
        }
        return dataset

    dataset["db_bytes"] = gen_report.get("file_bytes")
    dataset["dirty_rows"] = gen_report.get("dirty_rows")
    dataset["generation_seconds"] = gen_report.get("elapsed_seconds")
    dataset["generation_report"] = gen_report
    if verbose:
        sys.stderr.write("[bench] dataset ready rows=%d: %d bytes, %d dirty rows, "
                         "generation %.3fs (wall %.3fs)\n"
                         % (rows, dataset["db_bytes"], dataset["dirty_rows"],
                            dataset["generation_seconds"],
                            dataset["generation_wall_seconds"]))
    return dataset


def execute_scan(args, cli_abs, dataset, mode, repeat, work_dir, time_tool, verbose):
    rows = dataset["rows"]
    home = os.path.join(work_dir, "home-%d-%s-r%d" % (rows, mode, repeat))
    remove_home_under(work_dir, home)
    os.makedirs(home, exist_ok=True)
    env = dict(os.environ)
    env["PIISCAN_HOME"] = home

    run = {
        "mode": mode,
        "repeat": repeat,
        "home": home,
        "wall_seconds": None,
        "cli_duration_ms": None,
        "peak_rss_bytes": None,
        "status": None,
        "run_id": None,
        "tables_total": None,
        "rows_fetched": None,
        "rows_sampled": None,
        "rows_analyzed": None,
        "rows_scanned": None,
        "findings_total": None,
        "sidecar_bytes": None,
        "sidecar_path": None,
        "sidecar_note": None,
        "exit_code": None,
        "stdout_parse": None,
        "stdout_parse_note": None,
        "error": None,
    }

    conn_cmd = [cli_abs, "conn", "add", "--name", "bench", "--kind", "sqlite",
                "--sqlite-path", dataset["db_path"]]
    conn_result = run_command(conn_cmd, env=env, timeout=args.timeout_sec)
    if conn_result["exit_code"] != 0:
        run["exit_code"] = conn_result["exit_code"]
        run["error"] = {
            "stage": "conn_add",
            "message": "piiscan-cli conn add failed (exit %d)" % conn_result["exit_code"],
            "stderr_tail": tail(conn_result["stderr"], STDERR_PREVIEW_CHARS),
        }
        return run

    scan_cmd = [cli_abs, "scan", "--conn", "bench", "--mode", mode, "--json"]
    if time_tool is not None:
        scan_cmd = [time_tool["path"], time_tool["flag"]] + scan_cmd

    started = time.monotonic()
    scan_result = run_command(scan_cmd, env=env, timeout=args.timeout_sec)
    run["wall_seconds"] = round(time.monotonic() - started, 4)
    run["exit_code"] = scan_result["exit_code"]
    run["peak_rss_bytes"] = parse_peak_rss_bytes(scan_result["stderr"])

    obj, parse_mode = parse_scan_stdout(scan_result["stdout"])
    run["stdout_parse"] = parse_mode
    if obj is not None:
        summary = obj.get("summary") or {}
        stats = summary.get("stats") or {}
        run["status"] = summary.get("status")
        run["run_id"] = summary.get("run_id")
        run["cli_duration_ms"] = summary.get("duration_ms")
        run["tables_total"] = summary.get("tables_total")
        run["rows_scanned"] = summary.get("rows_scanned")
        run["findings_total"] = summary.get("findings_total")
        run["rows_fetched"] = stats.get("rows_fetched")
        run["rows_sampled"] = stats.get("rows_sampled")
        run["rows_analyzed"] = stats.get("rows_analyzed")
        sidecar_path, sidecar_bytes, sidecar_note = locate_sidecar(
            home, summary.get("run_id"))
        run["sidecar_path"] = sidecar_path
        run["sidecar_bytes"] = sidecar_bytes
        run["sidecar_note"] = sidecar_note

    if scan_result["timed_out"]:
        run["error"] = {
            "stage": "scan", "kind": "timeout",
            "message": "piiscan-cli scan timed out after %s seconds; process "
                       "group killed" % args.timeout_sec,
            "stderr_tail": tail(scan_result["stderr"], STDERR_PREVIEW_CHARS),
        }
        return run
    if scan_result["exit_code"] != 0:
        error = {
            "stage": "scan", "kind": "nonzero_exit",
            "message": "piiscan-cli scan exited with code %d" % scan_result["exit_code"],
            "stderr_tail": tail(scan_result["stderr"], STDERR_PREVIEW_CHARS),
        }
        if obj is None:
            error["stdout_head"] = head(scan_result["stdout"], STDOUT_PREVIEW_CHARS)
            error["stdout_tail"] = tail(scan_result["stdout"], STDOUT_PREVIEW_CHARS)
        run["error"] = error
        return run
    if obj is None:
        run["error"] = {
            "stage": "scan", "kind": "json_parse_failed",
            "message": "scan exited 0 but no JSON object could be parsed from "
                       "stdout; numbers are NOT reported rather than invented",
            "stdout_head": head(scan_result["stdout"], STDOUT_PREVIEW_CHARS),
            "stdout_tail": tail(scan_result["stdout"], STDOUT_PREVIEW_CHARS),
            "stderr_tail": tail(scan_result["stderr"], STDERR_PREVIEW_CHARS),
        }
        return run
    if parse_mode == "extracted":
        run["stdout_parse_note"] = ("CLI wrote non-JSON lines to stdout before "
                                    "the JSON object (known WARN-to-stdout bug, "
                                    "fix pending); reported numbers are the "
                                    "CLI's actual extracted JSON output")
    if verbose:
        sys.stderr.write("[bench] scan rows=%d mode=%s repeat=%d: wall=%.3fs "
                         "exit=%s status=%s duration_ms=%s rss=%s\n"
                         % (rows, mode, repeat, run["wall_seconds"],
                            run["exit_code"], run["status"], run["cli_duration_ms"],
                            run["peak_rss_bytes"]))
    return run


def compute_scan_summary(runs):
    ok = [r for r in runs if r.get("error") is None and r["exit_code"] == 0]
    walls = [r["wall_seconds"] for r in ok if r["wall_seconds"] is not None]
    durations = [r["cli_duration_ms"] for r in ok if r["cli_duration_ms"] is not None]
    rss_values = [r["peak_rss_bytes"] for r in ok if r["peak_rss_bytes"] is not None]
    return {
        "total": len(runs),
        "completed": len(ok),
        "failed": len(runs) - len(ok),
        "avg_wall_seconds": round(sum(walls) / len(walls), 4) if walls else None,
        "avg_cli_duration_ms": round(sum(durations) / len(durations), 2) if durations else None,
        "max_peak_rss_bytes": max(rss_values) if rss_values else None,
    }


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    rows_list, modes = validate_args(parser, args)

    work_dir = os.path.abspath(args.work_dir)
    cli_abs = os.path.abspath(args.cli)
    gen_abs = os.path.abspath(args.gen_script)

    if not os.path.isfile(cli_abs):
        print("error: CLI binary not found: %s" % cli_abs, file=sys.stderr)
        return 2
    if not os.path.isfile(gen_abs):
        print("error: generator script not found: %s" % gen_abs, file=sys.stderr)
        return 2
    try:
        os.makedirs(work_dir, exist_ok=True)
    except OSError as exc:
        print("error: cannot create work dir %s: %s" % (work_dir, exc), file=sys.stderr)
        return 2
    output_parent = os.path.abspath(os.path.dirname(args.output)) if args.output else None
    if args.output and output_parent:
        try:
            os.makedirs(output_parent, exist_ok=True)
        except OSError as exc:
            print("error: cannot create output parent %s: %s" % (output_parent, exc),
                  file=sys.stderr)
            return 2

    cli_version, cli_version_error = get_cli_version(cli_abs)
    cli_sha256 = sha256_file(cli_abs)
    is_darwin = sys.platform == "darwin"
    time_tool = None
    if os.path.isfile(TIME_TOOL_PATH) and os.access(TIME_TOOL_PATH, os.X_OK):
        time_tool = {"path": TIME_TOOL_PATH,
                     "flag": "-l" if is_darwin else "-v"}

    notes = []
    if time_tool is None:
        notes.append("%s unavailable; peak_rss_bytes reported as null (not estimated)"
                     % TIME_TOOL_PATH)
    if cli_version_error is not None:
        notes.append("cli --version failed; cli.version is null")

    generated_at = utc_now_iso()
    report = {
        "schema_version": SCHEMA_VERSION,
        "generated_at": generated_at,
        "timestamp": generated_at,
        "platform": {
            "system": platform.system(),
            "machine": platform.machine(),
            "platform": sys.platform,
        },
        "hostname": platform.node(),
        "python_version": platform.python_version(),
        "cli": {
            "path": cli_abs,
            "sha256": cli_sha256,
            "version": cli_version,
            "version_error": cli_version_error,
        },
        "work_dir": work_dir,
        "args": {
            "rows": rows_list,
            "modes": modes,
            "dirty_ratio": args.dirty_ratio,
            "seed": args.seed,
            "repeats": args.repeats,
            "reuse": args.reuse,
            "timeout_sec": args.timeout_sec,
            "gen_script": gen_abs,
            "cli": cli_abs,
            "output": os.path.abspath(args.output) if args.output else None,
        },
        "time_tool": time_tool,
        "notes": notes,
        "datasets": [],
        "summary": None,
        "interrupted": False,
    }

    failed_datasets = 0
    failed_runs = 0
    total_runs = 0
    interrupted = False
    try:
        for rows in rows_list:
            dataset = build_dataset(args, gen_abs, rows, work_dir, args.verbose)
            report["datasets"].append(dataset)
            if dataset["error"] is not None:
                failed_datasets += 1
                continue
            for mode in modes:
                for repeat in range(1, args.repeats + 1):
                    run = execute_scan(args, cli_abs, dataset, mode, repeat,
                                       work_dir, time_tool, args.verbose)
                    dataset["runs"].append(run)
                    total_runs += 1
                    if run.get("error") is not None or run["exit_code"] != 0:
                        failed_runs += 1
    except KeyboardInterrupt:
        interrupted = True
        print("\n[bench] interrupted by Ctrl-C; printing partial report",
              file=sys.stderr)

    for dataset in report["datasets"]:
        dataset["scan_summary"] = compute_scan_summary(dataset["runs"])
    report["interrupted"] = interrupted
    report["summary"] = {
        "datasets": len(report["datasets"]),
        "datasets_with_error": failed_datasets,
        "total_runs": total_runs,
        "completed_runs": total_runs - failed_runs,
        "failed_runs": failed_runs,
    }
    extracted_count = sum(1 for ds in report["datasets"]
                          for r in ds["runs"] if r["stdout_parse"] == "extracted")
    if extracted_count:
        notes.append("%d run(s) required JSON extraction from stdout because the "
                     "CLI emitted non-JSON lines first (known WARN-to-stdout bug)"
                     % extracted_count)

    payload = json.dumps(report, indent=2)
    print(payload)

    if interrupted:
        return 130
    if args.output:
        try:
            with open(os.path.abspath(args.output), "w", encoding="utf-8") as handle:
                handle.write(payload + "\n")
        except OSError as exc:
            print("error: could not write report to %s: %s"
                  % (os.path.abspath(args.output), exc), file=sys.stderr)
            return 2
    if failed_runs or failed_datasets:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())