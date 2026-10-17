#!/usr/bin/env bash
# Correctness backpressure: fmt, clippy (CI treats warnings as errors), and the
# unit tests of both crates. Output is kept to errors only.
set -uo pipefail
cd "$(dirname "$0")/.."
fail=0
if ! cargo fmt --all --check >/tmp/ar_fmt.log 2>&1; then
  echo "FMT FAILED"; head -40 /tmp/ar_fmt.log; fail=1
fi
if ! cargo clippy --workspace --all-targets -- -D warnings >/tmp/ar_clippy.log 2>&1; then
  echo "CLIPPY FAILED"; grep -E "^(error|warning)" -A 10 /tmp/ar_clippy.log | head -80; fail=1
fi
if ! cargo test --workspace --profile ar \
    --config 'profile.ar.inherits="release"' --config 'profile.ar.lto=false' \
    --config 'profile.ar.codegen-units=16' --config 'profile.ar.incremental=true' \
    --config 'profile.ar.debug=false' >/tmp/ar_test.log 2>&1; then
  echo "TESTS FAILED"; grep -E "^(test .*FAILED|failures:|---- |thread .*panicked|error)" -A 6 /tmp/ar_test.log | head -80; fail=1
fi
exit $fail
