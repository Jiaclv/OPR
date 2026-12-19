#!/bin/sh
set -e
log=/work/evidence/T02/cargo-verification.txt
discovery=/work/evidence/T02/discovery.txt
execution=/work/evidence/T02/execution.txt
reconcile=/work/evidence/T02/reconciliation.txt
{
  echo "## cargo fmt --check"
  cargo fmt --all -- --check
  echo "## cargo clippy"
  cargo clippy --workspace --all-targets --locked -- -D warnings
  echo "## cargo test workspace discovery (single invocation)"
} > "$log" 2>&1
cargo test --workspace --locked -- --list > "$discovery" 2>&1
cat "$discovery" >> "$log"
echo "## cargo test workspace" >> "$log"
cargo test --workspace --locked > "$execution" 2>&1
cat "$execution" >> "$log"
python3 /work/tools/reconcile_tests.py "$discovery" "$execution" > "$reconcile" 2>&1
cat "$reconcile" >> "$log"
echo "verify_ok"
