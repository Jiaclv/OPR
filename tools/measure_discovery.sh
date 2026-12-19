#!/bin/sh
# Measure discovery cost: single workspace invocation vs legacy per-target loop.
set -e
out=/work/evidence/T02/discovery-timing.txt
{
  echo "# environment: oprs-builder:1.90, rustc 1.90.0, warm target cache, same fixture database and reference data"
  start=$(date +%s%N)
  cargo test --workspace --locked -- --list >/dev/null 2>&1
  end=$(date +%s%N)
  echo "single_invocation_discovery_ms=$(( (end-start)/1000000 ))"
  targets=$(cargo test --workspace --locked -- --list 2>/dev/null | grep -c -E 'Running|Doc-tests' || true)
  echo "single_invocation_listed_targets=$targets"
  start=$(date +%s%N)
  count=0
  for f in /work/crates/compat-tests/tests/*.rs; do
    name=$(basename "$f" .rs)
    cargo test --locked -p compat-tests --test "$name" -- --list >/dev/null 2>&1
    count=$((count+1))
  done
  end=$(date +%s%N)
  echo "per_target_loop_invocations=$count"
  echo "per_target_loop_ms=$(( (end-start)/1000000 ))"
} > "$out"
cat "$out"
