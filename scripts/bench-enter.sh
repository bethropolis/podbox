#!/usr/bin/env bash
# bench-enter.sh — baseline timings and podman spawn counts for the warm
# enter/exec paths (spec 01/P0). Read-only: benchmarks `exec -- true`,
# `list` and `status` against an already-running container.
#
# Usage: scripts/bench-enter.sh [podbox-binary] [container]
#   podbox-binary  default: $PODBOX_BIN or `podbox` on PATH
#   container      default: rust-dev
# Env: BENCH_WARMUP (default 2), BENCH_RUNS (default 10)
#
# Uses hyperfine when available (a dev tool, not a build dependency);
# otherwise falls back to a simple timing loop. When strace is present,
# also reports how many podman processes a warm `exec` spawns.
set -euo pipefail

BIN="${1:-${PODBOX_BIN:-podbox}}"
CONTAINER="${2:-rust-dev}"
WARMUP="${BENCH_WARMUP:-2}"
RUNS="${BENCH_RUNS:-10}"

if [[ "$BIN" == */* ]]; then
    [ -x "$BIN" ] || { echo "bench-enter: podbox binary not executable: $BIN" >&2; exit 1; }
    BIN_PATH="$BIN"
else
    BIN_PATH="$(command -v "$BIN")" || { echo "bench-enter: podbox binary not found: $BIN" >&2; exit 1; }
fi

echo "== podbox enter/exec baseline =="
echo "binary:    $BIN_PATH"
"$BIN" --version || true
echo "container: $CONTAINER ($(date -Is))"
echo

q() { printf '%q ' "$@"; }
EXEC_CMD="$(q "$BIN" exec -C "$CONTAINER" -- true)"
LIST_CMD="$(q "$BIN" list)"
STATUS_CMD="$(q "$BIN" status -C "$CONTAINER")"

if command -v hyperfine >/dev/null 2>&1; then
    # One invocation per command: `--named` differs across hyperfine
    # majors (removed in 2.0), and separate runs keep the labels obvious.
    echo "-- exec true (warm)"
    hyperfine --warmup "$WARMUP" --runs "$RUNS" "$EXEC_CMD"
    echo "-- list"
    hyperfine --warmup "$WARMUP" --runs "$RUNS" "$LIST_CMD"
    echo "-- status"
    hyperfine --warmup "$WARMUP" --runs "$RUNS" "$STATUS_CMD"
else
    echo "hyperfine not found; falling back to a timing loop" >&2
    for cmd in "$EXEC_CMD" "$LIST_CMD" "$STATUS_CMD"; do
        echo "-- $cmd"
        times=""
        i=0
        while [ "$i" -lt "$RUNS" ]; do
            start=$(date +%s%N)
            eval "$cmd" >/dev/null 2>&1
            end=$(date +%s%N)
            times="$times $(( (end - start) / 1000000 ))"
            i=$((i + 1))
        done
        echo "$times" | tr ' ' '\n' | grep -v '^$' | sort -n | awk '
            { a[NR] = $1; }
            END {
                mid = (NR % 2) ? a[(NR + 1) / 2] : (a[NR / 2] + a[NR / 2 + 1]) / 2;
                printf "  min %s ms, median %s ms, max %s ms (n=%d)\n", a[1], mid, a[NR], NR;
            }'
    done
fi

echo
if command -v strace >/dev/null 2>&1; then
    trace_file="$(mktemp)"
    trap 'rm -f "$trace_file"' EXIT
    strace -f -e trace=execve -o "$trace_file" "$BIN" exec -C "$CONTAINER" -- true >/dev/null 2>&1 || true
    total=$(grep -c 'execve(' "$trace_file" || true)
    podman_spawned=$(grep -c 'execve("/usr/bin/podman"' "$trace_file" || true)
    podman_alt=$(grep -c 'execve("/usr/local/bin/podman"' "$trace_file" || true)
    echo "strace execve counts for warm \`exec -- true\`: total=$total podman=$((podman_spawned + podman_alt))"
else
    echo "strace not found; skipping spawn counts"
fi
