#!/bin/sh
# Run the offline harness in a network namespace that has only loopback.
#
# The namespace is the hard guarantee behind "no request leaves this machine": there is no
# route out, so a fallback, a specialist lane or a typo cannot reach a real engine, and the
# real SearXNG on 127.0.0.1:8888 is not visible from here either.
set -eu
cd "$(dirname "$0")"
exec unshare -rn sh -c 'ip link set lo up 2>/dev/null || true; exec python3 harness.py "$@"' sh "$@"
