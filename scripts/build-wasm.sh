#!/usr/bin/env bash
# Build the podbox-wasm Studio bindings and drop the artifacts into the
# website, which are committed to git (deterministic deploys, works offline).
set -euo pipefail

# ── colour ────────────────────────────────────────────────────────────────
if [[ -t 1 && -z "${NO_COLOR:-}" ]]; then
  BOLD=$'\e[1m' CYAN=$'\e[36m' GREEN=$'\e[32m' YELLOW=$'\e[33m' RED=$'\e[31m' RST=$'\e[0m'
else
  BOLD='' CYAN='' GREEN='' YELLOW='' RED='' RST=''
fi
step() { printf '  %s==>%s %s%s%s\n' "$CYAN" "$RST" "$BOLD" "$1" "$RST"; }
ok() { printf '  %s✔%s %s\n' "$GREEN" "$RST" "$1"; }
warn() { printf '  %s!%s %s\n' "$YELLOW" "$RST" "$1"; }
die() {
  printf '  %s✗%s %s\n' "$RED" "$RST" "$1" >&2
  exit 1
}

# ── locate wasm-pack (PATH first, then mise installs) ─────────────────────
# Candidates are verified with `--version`: a mise shim with no activated
# version resolves on PATH but fails to run, so it must be skipped.
find_wasm_pack() {
  local candidate
  candidate="$(command -v wasm-pack 2>/dev/null)" || candidate=""
  if [[ -n "$candidate" ]] && "$candidate" --version &>/dev/null; then
    printf '%s' "$candidate"
    return 0
  fi
  local mise_bin
  mise_bin="$(find "${MISE_DATA_DIR:-$HOME/.local/share/mise}/installs" -maxdepth 2 -type f -path '*wasm-pack/wasm-pack' 2>/dev/null | sort -V | tail -n 1)"
  if [[ -n "$mise_bin" ]] && "$mise_bin" --version &>/dev/null; then
    printf '%s' "$mise_bin"
    return 0
  fi
  return 1
}

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="$REPO_ROOT/website/src/wasm"

step "Locating wasm-pack"
WASM_PACK="$(find_wasm_pack)" || die "wasm-pack not found (cargo install wasm-pack, or: mise install github:wasm-bindgen/wasm-pack)"
ok "using $WASM_PACK ($("$WASM_PACK" --version))"

# wasm-opt (binaryen) is mandatory when CI=true: a CI run must never ship
# an unoptimized wasm silently. Locally it stays warn-only so a dev box
# without binaryen can still build Studio bindings. Checked before the
# build so CI fails fast instead of after compiling.
step "Locating wasm-opt"
WASM_OPT=""
if command -v wasm-opt &>/dev/null; then
  WASM_OPT="$(command -v wasm-opt)"
  ok "using $WASM_OPT"
elif [[ "${CI:-}" == "true" ]]; then
  die "wasm-opt not found but CI=true: binaryen is mandatory in CI (apt-get install binaryen, brew install binaryen, or mise install binaryen)"
else
  warn "wasm-opt not found, skipping size optimization (install binaryen to optimize; mandatory when CI=true)"
fi

step "Building podbox-wasm for wasm32-unknown-unknown"
"$WASM_PACK" build "$REPO_ROOT/crates/podbox-wasm" \
  --target web \
  --out-dir "$OUT_DIR" \
  --release

# Build artifacts the website doesn't need.
rm -f "$OUT_DIR/.gitignore" "$OUT_DIR/package.json"

# Optimize WASM size when binaryen is available. Presence was already
# enforced above under CI=true, so this is warn-only locally.
if [[ -n "$WASM_OPT" ]]; then
  step "Optimizing with wasm-opt"
  "$WASM_OPT" -O3 "$OUT_DIR/podbox_wasm_bg.wasm" -o "$OUT_DIR/podbox_wasm_bg.wasm"
fi

# Size budget for the committed bindings: 1 MiB, ~80 KiB of headroom over
# today's 965,221-byte wasm-opt build — enough for normal growth, not enough
# to absorb a heavyweight crate slipping into the wasm graph. Enforced only
# under CI=true (same policy as wasm-opt: local builds warn). Raising the
# constant is a deliberate decision, never the fix for a red build.
MAX_WASM_BYTES=1048576

WASM_BG="$OUT_DIR/podbox_wasm_bg.wasm"
[[ -f "$WASM_BG" ]] || die "expected $WASM_BG after the build, but it is missing"
WASM_BYTES="$(wc -c < "$WASM_BG" | tr -d '[:space:]')"
[[ "$WASM_BYTES" =~ ^[0-9]+$ ]] || die "could not read the size of $WASM_BG"
WASM_KIB=$((WASM_BYTES / 1024))
if ((WASM_BYTES > MAX_WASM_BYTES)); then
  size_report="$WASM_BG is ${WASM_BYTES} bytes (${WASM_KIB} KiB), over the ${MAX_WASM_BYTES}-byte budget"
  if [[ "${CI:-}" == "true" ]]; then
    die "$size_report — shrink the wasm surface (keep heavy deps out of the non-cli build) or raise MAX_WASM_BYTES in scripts/build-wasm.sh deliberately"
  fi
  warn "$size_report (CI fails on this; local builds only warn)"
else
  ok "wasm size ${WASM_BYTES} bytes (${WASM_KIB} KiB), budget ${MAX_WASM_BYTES} bytes"
fi

ok "WASM build complete in website/src/wasm"
ls -la "$OUT_DIR"
