# Offline performance harness

Live `wsc` latency is the network's: the SearXNG answer alone takes seconds. That makes a live
run useless for measuring this crate's own work, so this harness removes the network from the
loop: a fake SearXNG on loopback replays fixed synthetic answers, and the runner reports what a
run costs on the CPU.

```
benchmarks/perf/
  corpus.py      the fixed SearXNG responses, one table of rows per query
  fake_searx.py  the loopback server that replays them and logs every request
  harness.py     bench, golden, compare, prove-block and requests modes
  run.sh         the wrapper that puts all of it in a network namespace
  golden/        the recorded --json output of every case, compared byte for byte
```

## Run it

```sh
benchmarks/perf/run.sh bench --runs 21     # CPU and wall time per case, median and spread
benchmarks/perf/run.sh compare             # every case must match golden/ byte for byte
benchmarks/perf/run.sh golden              # re-record golden/ (only when behaviour is meant to change)
benchmarks/perf/run.sh requests            # every request one run of each case sent
benchmarks/perf/run.sh prove-block         # show that the fallbacks cannot reach the network
```

`run.sh` needs unprivileged user namespaces (`unshare -rn`). The binary is
`rust/target/release/wsc`; override with `--wsc PATH`.

The second stage and the ranker also have a closer measurement that skips process startup:

```sh
cd rust && cargo test --release --test perf_verify -- --ignored --nocapture
```

That times `html::extract_text` on a page at the 512 KB read cap, `passages::split_windows`,
`passages::score_passage`, `passages::rerank_with_passages` on three pages, and `util::refine`
on a 300-row draw. It is a timing run, so it prints numbers instead of asserting them; its
fixture-shape checks do run in the normal suite.

## What it measures

`bench` reports, per case, the **CPU time** (`user` + `system`, read from
`getrusage(RUSAGE_CHILDREN)` around one child) and the **wall time**, each as median, min, p90
and max over the requested runs.

CPU time is the number to compare across commits: it counts only the work the process did, so
scheduler noise and the pace sleep do not move it. Wall time is reported for context and is not
the comparison metric:

- every run includes about 0.8 ms of process startup (exec, dynamic linking, runtime init),
  which no change in this crate can remove;
- `--deep` asks two or three angles, and `util::pace` holds one live query per second across
  them. That sleep is inside the measured wall time (about 2 s for the deep cases) and was not
  changed. It costs no CPU, which is the other reason CPU is the metric.

The pace file and the cache are pointed at a fresh temporary directory per run
(`XDG_CACHE_HOME`, `WSC_CACHE_DIR`, `HOME`, `TMPDIR`), and every case passes `--no-cache` and
`WSC_NO_CACHE=1`, so no measured run reads or writes the operator's real cache or pacing state,
and no run inherits the previous run's pace stamp.

## Golden output

`golden/<case>.json` is the exact stdout of one run of that case, and `golden/<case>.err` is the
exact stderr (empty for every case today). `compare` fails on any byte difference.

No field is normalized, and that is a claim worth stating: the `--json` row carries title, url,
snippet, engines, published and passage, none of which is read from a clock. The route is fixed
by the arguments, the cache is off, and the fake answers are literals, so a difference is a
behaviour change and not drift. If a future case ever carries a timestamp, it must be named here
and normalized explicitly, not silently.

## Hermeticity

The whole harness runs inside `unshare -rn`: a user namespace with its own network namespace
whose only interface is loopback. There is no route out, so no request can leave the machine,
and the real SearXNG on `127.0.0.1:8888` is not reachable from inside it either. Three further
layers, each verified:

- `harness.py` refuses to run if a TCP connection to one of three external addresses succeeds,
  so it cannot be started outside the namespace by accident;
- the child environment sets `http_proxy`/`https_proxy` to a dead loopback port with
  `no_proxy=127.0.0.1`, so a request that somehow escaped would fail rather than reach a site;
- `run.sh prove-block` forces the answer thin and shows all five fallback backends refused
  before they could connect. That exercises the real fallback path, so it proves the block on
  the code that would leave the machine, not only on a probe.

The systemd route is avoided on purpose: `searx_ask` asks systemd to start the user unit only
when the SearXNG request itself errors. The fake server always answers, so a thin answer takes
the fallback path and the live unit is never touched.

Every request the process makes is served by `fake_searx.py` and logged; `requests` prints the
log, so an unexpected lane or a changed query spelling is visible instead of implicit.

## What it does not measure

- **The live web.** The answers are synthetic, fixed and local. No engine is asked, no page is
  fetched, and nothing here is a claim about live latency or about the quality of a real answer.
- **`--verify`'s network path.** The SSRF guard refuses loopback and private hosts, so a
  hermetic run cannot fetch a page. The CPU side of the second stage is measured by
  `rust/tests/perf_verify.rs` on fixed pages instead. The read cap, the window size and the
  scoring are the production ones.
- **TLS.** The fake server speaks plain HTTP, so a run does not include a handshake.
- **The cache.** Every case disables it. Cache hit and miss cost is not measured here.
- **Other routes.** `--broad`, `--fresh`, `--source` other than `web`, and the specialist lanes
  are not exercised; the cases are the plain, `--deep`, and ranking-heavy shapes.
- **Ranking quality.** The golden files guard that the output does not change; they say nothing
  about whether it is good.
- **Other machines.** The numbers are this machine's, like any timing.
