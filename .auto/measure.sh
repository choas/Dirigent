#!/usr/bin/env bash
# Autoresearch benchmark: headless energy / smoothness session of the real app.
# Builds the optimized test target (profile "ar": release without LTO, 16 CGUs,
# incremental) and runs src/app/bench.rs, which prints METRIC lines.
set -euo pipefail
cd "$(dirname "$0")/.."

PROFILE_ARGS=(--profile ar
  --config 'profile.ar.inherits="release"'
  --config 'profile.ar.lto=false'
  --config 'profile.ar.codegen-units=16'
  --config 'profile.ar.incremental=true'
  --config 'profile.ar.debug=false')

t0=$(date +%s)
if ! cargo test --no-run "${PROFILE_ARGS[@]}" --bin dirigent >/tmp/ar_build.log 2>&1; then
  grep -E "^(error|warning)" -A 8 /tmp/ar_build.log | head -60
  echo "BUILD FAILED"
  exit 1
fi
t1=$(date +%s)
echo "build_s=$((t1 - t0))"

BENCH_RUNS="${BENCH_RUNS:-3}" cargo test "${PROFILE_ARGS[@]}" --bin dirigent \
  bench::energy_session -- --ignored --nocapture --test-threads=1 2>&1 \
  | grep -E "^(PHASE|METRIC|---|test result|thread .* panicked|panicked at)" \
  | sed -E 's/^(test result.*)$/\1/'
