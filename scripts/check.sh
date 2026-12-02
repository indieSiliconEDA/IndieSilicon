#!/usr/bin/env bash
# One command for "are the checks green?", with a compact summary and no raw build output.
# Usage (from the repo root, Git Bash):
#   scripts/check.sh            Rust: fmt + clippy + tests, then app: lint + tests + build
#   scripts/check.sh --rust     Rust only          scripts/check.sh --app   app only
#   scripts/check.sh --quick    fmt only (a few seconds; use it to test the script itself)
# Full logs go to $CHECK_LOG_DIR/<worktree name> (default F:/IndieSilicon-downloads/check-logs), never to the terminal.
# Exit code 0 only if every step passed.
set -u
cd "$(dirname "$0")/.." || exit 2
LOG="${CHECK_LOG_DIR:-/f/IndieSilicon-downloads/check-logs}/$(basename "$PWD")"  # one folder per worktree: agents run this at the same time
mkdir -p "$LOG"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-3}"
mode="${1:-all}"
fail=0

step() { # step <name> <command...>   runs it, stores the log, prints one line
  local name="$1"; shift
  local log="$LOG/$name.log"
  if "$@" >"$log" 2>&1; then
    printf 'PASS  %-10s %s\n' "$name" "$(summary "$name" "$log")"
  else
    printf 'FAIL  %-10s %s\n' "$name" "(log: $log)"
    # the first few lines that explain the failure
    grep -E '^(error|warning: unused|Diff in)|FAILED|panicked|✗|FAIL |Error:' "$log" | head -8 | sed 's/^/        /'
    fail=1
  fi
}

summary() { # summary <name> <log>   one short fact per step
  case "$1" in
    clippy) echo "no warnings" ;;
    test)   grep -E '^test result: ok' "$2" | awk '{p+=$4; i+=$8} END {printf "%d groups... %d passed, %d ignored\n", NR, p, i}' ;;
    vitest) grep -E 'Tests ' "$2" | tail -1 | sed 's/^ *//' ;;
    build)  grep -E 'built in' "$2" | tail -1 | sed 's/\x1b\[[0-9;]*m//g' ;;
    *)      echo ok ;;
  esac
}

if [ "$mode" != "--app" ]; then
  step fmt    cargo fmt --all --check
  [ "$mode" = "--quick" ] && { [ $fail -eq 0 ] && echo "quick check passed"; exit $fail; }
  step clippy cargo clippy --workspace --all-targets -- -D warnings
  step test   cargo test --workspace
fi
if [ "$mode" != "--rust" ] && [ "$mode" != "--quick" ]; then
  pushd app >/dev/null || exit 2
  step lint   npm run lint
  step vitest npm test
  step build  npm run build
  popd >/dev/null
fi
[ $fail -eq 0 ] && echo "ALL GREEN"
exit $fail
