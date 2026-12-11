"""Offline measurement harness for the wsc search and fetch path.

Three jobs:

    bench     run every case N times and report CPU and wall time per run
    golden    record the --json output of every case as the reference bytes
    compare   fail on any byte difference against the recorded reference

Every case runs wsc against fake_searx.py on loopback, with its own cache and pace state in a
temporary directory. The harness refuses to run unless outbound network is unreachable, which
run.sh guarantees by putting the whole process tree in a network namespace with only loopback.
Nothing here sends a live query: see README.md.
"""

import argparse
import json
import os
import resource
import shutil
import socket
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from fake_searx import FakeSearx

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent

# One case per shape the ranker and the renderer actually see. `expect` is what a run must exit
# with; a wsc that answers nothing exits 2, and the harness treats that as a failure.
CASES = [
    {
        "name": "keyword",
        "args": ["search", "django migrations squash"],
    },
    {
        "name": "question",
        "args": [
            "search",
            "how does provisioned concurrency keep lambda cold starts away after a deploy",
        ],
    },
    {
        "name": "medium",
        "args": [
            "search",
            "how much does provisioned concurrency cost for lambda functions",
        ],
    },
    {
        "name": "deep_vs",
        "args": ["search", "sqlite vs duckdb analytics", "--deep", "--limit", "20"],
    },
    {
        "name": "deep_question",
        "args": [
            "search",
            "how does provisioned concurrency keep lambda cold starts away after a deploy",
            "--deep",
        ],
    },
    {
        "name": "turkish",
        "args": ["search", "deprem sigortası zorunlu mu"],
    },
    {
        "name": "limit30",
        "args": ["search", "rust async runtime comparison", "--limit", "30"],
    },
]

FLAGS = ["--json", "--no-cache"]

EXTERNAL_PROBES = [("1.1.1.1", 80), ("140.82.121.4", 443), ("8.8.8.8", 53)]


def external_network_is_reachable():
    """True when a TCP connection can leave the machine. The harness must never see True."""
    for host, port in EXTERNAL_PROBES:
        sock = socket.socket()
        sock.settimeout(0.4)
        try:
            sock.connect((host, port))
            return True
        except OSError:
            continue
        finally:
            sock.close()
    return False


def default_wsc():
    return REPO / "rust" / "target" / "release" / "wsc"


def run_env(state_root, searx_url):
    """A fixed environment: isolated cache and pace state, and a dead proxy for a second layer.

    ureq reads http_proxy/https_proxy and NO_PROXY from the environment, so with a dead proxy
    and 127.0.0.1 exempted any request that somehow escaped the namespace would still fail
    instead of reaching the network.
    """
    cache = state_root / "cache"
    home = state_root / "home"
    tmp = state_root / "tmp"
    for path in (cache, home, tmp):
        path.mkdir(parents=True, exist_ok=True)
    return {
        "PATH": "/usr/bin:/bin",
        "LANG": "C.UTF-8",
        "LC_ALL": "C.UTF-8",
        "HOME": str(home),
        "TMPDIR": str(tmp),
        "XDG_CACHE_HOME": str(cache / "xdg"),
        "WSC_CACHE_DIR": str(cache / "wsc"),
        "WSC_NO_CACHE": "1",
        "WEBSEARCH_SEARXNG": searx_url,
        "http_proxy": "http://127.0.0.1:1",
        "https_proxy": "http://127.0.0.1:1",
        "HTTP_PROXY": "http://127.0.0.1:1",
        "HTTPS_PROXY": "http://127.0.0.1:1",
        "no_proxy": "127.0.0.1,localhost",
        "NO_PROXY": "127.0.0.1,localhost",
    }


def one_run(wsc, case, searx_url, state_root):
    """Run one case once: (stdout, stderr, cpu seconds, wall seconds, exit code)."""
    cmd = [str(wsc)] + case["args"] + FLAGS
    env = run_env(state_root, searx_url)
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    started = time.perf_counter()
    proc = subprocess.run(
        cmd,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        cwd=str(HERE),
    )
    wall = time.perf_counter() - started
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    cpu = (after.ru_utime - before.ru_utime) + (after.ru_stime - before.ru_stime)
    return proc.stdout, proc.stderr, cpu, wall, proc.returncode


def percentile(values, fraction):
    ordered = sorted(values)
    if not ordered:
        return 0.0
    index = int(round((len(ordered) - 1) * fraction))
    return ordered[index]


def summarise(values):
    return {
        "median": statistics.median(values),
        "min": min(values),
        "p90": percentile(values, 0.9),
        "max": max(values),
        "mad": statistics.median([abs(v - statistics.median(values)) for v in values]),
    }


def check_clean(case, stderr, code, misses):
    problems = []
    if code != 0:
        problems.append("%s: exit %d" % (case["name"], code))
    if stderr.strip():
        problems.append("%s: stderr was not empty: %r" % (case["name"], stderr[:400]))
    if misses:
        problems.append("%s: unknown query asked: %r" % (case["name"], misses))
    return problems


def mode_bench(args):
    wsc = Path(args.wsc).resolve()
    if not wsc.exists():
        raise SystemExit("no binary at %s; run cargo build --release in rust/" % wsc)
    rows = []
    with FakeSearx() as server:
        state_base = Path(tempfile.mkdtemp(prefix="wsc-perf-bench-"))
        try:
            for case in CASES:
                server.clear()
                for index in range(args.warmup):
                    one_run(
                        wsc, case, server.url, state_base / case["name"] / ("warm%d" % index)
                    )
                cpu, wall = [], []
                problems = []
                for index in range(args.runs):
                    state_root = state_base / case["name"] / ("run%d" % index)
                    out, err, cpu_s, wall_s, code = one_run(
                        wsc, case, server.url, state_root
                    )
                    cpu.append(cpu_s * 1000.0)
                    wall.append(wall_s * 1000.0)
                    problems.extend(
                        check_clean(case, err, code, server.misses)
                        if index == 0
                        else []
                    )
                    shutil.rmtree(state_root, ignore_errors=True)
                    if code != 0 or not out.strip():
                        problems.append(
                            "%s: run %d produced no answer (exit %d)" % (case["name"], index, code)
                        )
                        break
                if problems:
                    print("\n".join(problems), file=sys.stderr)
                    raise SystemExit(1)
                row = {
                    "case": case["name"],
                    "runs": len(cpu),
                    "cpu_ms": summarise(cpu),
                    "wall_ms": summarise(wall),
                }
                rows.append(row)
                print(
                    "%-14s n=%-3d cpu_ms median=%8.2f min=%8.2f p90=%8.2f max=%8.2f"
                    "  wall_ms median=%8.2f min=%8.2f max=%8.2f"
                    % (
                        row["case"],
                        row["runs"],
                        row["cpu_ms"]["median"],
                        row["cpu_ms"]["min"],
                        row["cpu_ms"]["p90"],
                        row["cpu_ms"]["max"],
                        row["wall_ms"]["median"],
                        row["wall_ms"]["min"],
                        row["wall_ms"]["max"],
                    )
                )
            total = sum(r["cpu_ms"]["median"] for r in rows)
            print("\ncpu_ms median sum over cases: %.2f" % total)
            print(json.dumps({"rows": rows, "cpu_ms_median_sum": total}, indent=2))
        finally:
            shutil.rmtree(state_base, ignore_errors=True)


def mode_golden(args):
    wsc = Path(args.wsc).resolve()
    out_dir = Path(args.golden_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    with FakeSearx() as server:
        state_base = Path(tempfile.mkdtemp(prefix="wsc-perf-golden-"))
        try:
            for case in CASES:
                server.clear()
                state_root = state_base / case["name"]
                out, err, _cpu, _wall, code = one_run(wsc, case, server.url, state_root)
                problems = check_clean(case, err, code, server.misses)
                if problems:
                    print("\n".join(problems), file=sys.stderr)
                    raise SystemExit(1)
                (out_dir / (case["name"] + ".json")).write_bytes(out)
                (out_dir / (case["name"] + ".err")).write_bytes(err)
                print("%-14s %5d bytes stdout, %d bytes stderr" % (case["name"], len(out), len(err)))
                shutil.rmtree(state_root, ignore_errors=True)
        finally:
            shutil.rmtree(state_base, ignore_errors=True)


def mode_compare(args):
    wsc = Path(args.wsc).resolve()
    golden_dir = Path(args.golden_dir)
    failures = 0
    with FakeSearx() as server:
        state_base = Path(tempfile.mkdtemp(prefix="wsc-perf-compare-"))
        try:
            for case in CASES:
                server.clear()
                state_root = state_base / case["name"]
                out, err, _cpu, _wall, code = one_run(wsc, case, server.url, state_root)
                problems = check_clean(case, err, code, server.misses)
                for label, produced, suffix in (
                    ("stdout", out, ".json"),
                    ("stderr", err, ".err"),
                ):
                    want_path = golden_dir / (case["name"] + suffix)
                    if not want_path.exists():
                        problems.append("%s: no golden %s" % (case["name"], want_path))
                        continue
                    want = want_path.read_bytes()
                    if produced != want:
                        problems.append(
                            "%s: %s differs from golden (%d vs %d bytes)"
                            % (case["name"], label, len(produced), len(want))
                        )
                if problems:
                    failures += 1
                    print("FAIL " + "\n     ".join(problems), file=sys.stderr)
                else:
                    print("ok   %-14s %d bytes stdout identical" % (case["name"], len(out)))
                shutil.rmtree(state_root, ignore_errors=True)
        finally:
            shutil.rmtree(state_base, ignore_errors=True)
    if failures:
        raise SystemExit("%d case(s) differ from the golden output" % failures)


def mode_prove_block(args):
    """Negative test: with the answer forced thin, every fallback must fail to connect.

    This is the proof that the harness cannot reach a real engine. The fake server still
    answers, so wsc takes its own fallback route instead of its "SearXNG is not answering"
    route (which would ask systemd to start the user unit, outside this namespace).
    """
    wsc = Path(args.wsc).resolve()
    names = ["mwmbl", "purili", "ddg-lite", "ddg-html", "bing"]
    with FakeSearx() as server:
        server.force_empty = True
        state_root = Path(tempfile.mkdtemp(prefix="wsc-perf-block-"))
        try:
            _out, err, _cpu, _wall, code = one_run(
                wsc, CASES[0], server.url, state_root
            )
        finally:
            shutil.rmtree(state_root, ignore_errors=True)
    text = err.decode("utf-8", "replace")
    reached = [name for name in names if "backend %s: " % name not in text]
    answered = [line for line in text.splitlines() if "HTTP 2" in line or "HTTP 4" in line]
    if code == 0:
        print("FAIL: the run answered with no results to answer from", file=sys.stderr)
        raise SystemExit(1)
    if reached:
        print("FAIL: these backends were never refused: %r" % reached, file=sys.stderr)
        print(text, file=sys.stderr)
        raise SystemExit(1)
    if answered:
        print("FAIL: a backend got an HTTP response: %r" % answered, file=sys.stderr)
        raise SystemExit(1)
    print("all %d fallback backends were refused before a request left the machine" % len(names))
    for line in text.splitlines():
        print("   " + line)


def mode_requests(args):
    wsc = Path(args.wsc).resolve()
    with FakeSearx() as server:
        state_base = Path(tempfile.mkdtemp(prefix="wsc-perf-requests-"))
        try:
            for case in CASES:
                server.clear()
                _out, err, _cpu, _wall, code = one_run(
                    wsc, case, server.url, state_base / case["name"]
                )
                print("%s (exit %d, %d request(s))" % (case["name"], code, len(server.requests)))
                for entry in server.requests:
                    print("   %-8s %3d %6d bytes  q=%r" % (
                        entry["path"], entry["status"], entry["bytes"], entry["q"]
                    ))
                if server.misses:
                    print("   MISSES: %r" % server.misses)
                if err.strip():
                    print("   stderr: %r" % err[:300])
        finally:
            shutil.rmtree(state_base, ignore_errors=True)


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="mode", required=True)

    bench = sub.add_parser("bench", help="time every case")
    bench.add_argument("--runs", type=int, default=21)
    bench.add_argument("--warmup", type=int, default=3)
    bench.add_argument("--wsc", default=str(default_wsc()))

    golden = sub.add_parser("golden", help="record the reference --json output")
    golden.add_argument("--wsc", default=str(default_wsc()))
    golden.add_argument("--golden-dir", default=str(HERE / "golden"))

    compare = sub.add_parser("compare", help="fail on any output difference")
    compare.add_argument("--wsc", default=str(default_wsc()))
    compare.add_argument("--golden-dir", default=str(HERE / "golden"))

    requests = sub.add_parser("requests", help="print every request one run of each case sent")
    requests.add_argument("--wsc", default=str(default_wsc()))

    block = sub.add_parser(
        "prove-block", help="show that every fallback is refused, so nothing leaves the machine"
    )
    block.add_argument("--wsc", default=str(default_wsc()))

    args = parser.parse_args(argv)
    if external_network_is_reachable():
        raise SystemExit(
            "refusing to run: outbound network is reachable. Run through "
            "benchmarks/perf/run.sh, which puts the harness in a network namespace with only "
            "loopback."
        )
    print(
        "hermetic: %d external endpoint(s) refused, loopback only"
        % len(EXTERNAL_PROBES)
    )
    if args.mode == "bench":
        mode_bench(args)
    elif args.mode == "golden":
        mode_golden(args)
    elif args.mode == "compare":
        mode_compare(args)
    elif args.mode == "prove-block":
        mode_prove_block(args)
    else:
        mode_requests(args)


if __name__ == "__main__":
    main(sys.argv[1:])
