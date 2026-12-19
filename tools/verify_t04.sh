#!/bin/sh
set -e
if [ -f /work/.data/fixture_database_url ]; then
  OPRS_TEST_DATABASE_T04=$(cat /work/.data/fixture_database_url)
  export OPRS_TEST_DATABASE_T04
fi
log=/work/evidence/T04/cargo-verification.txt
discovery=/work/evidence/T04/discovery.txt
execution=/work/evidence/T04/execution.txt
reconcile=/work/evidence/T04/reconciliation.txt
{
  echo "## cargo fmt --check"
  cargo fmt --all -- --check
  echo "## cargo clippy"
  cargo clippy --workspace --all-targets --locked -- -D warnings
} > "$log" 2>&1
echo "## cargo test workspace discovery (single invocation)" >> "$log"
cargo test --workspace --locked -- --list > "$discovery" 2>&1
cat "$discovery" >> "$log"
echo "## cargo test workspace" >> "$log"
cargo test --workspace --locked > "$execution" 2>&1
cat "$execution" >> "$log"
python3 /work/tools/reconcile_tests.py "$discovery" "$execution" > "$reconcile" 2>&1
cat "$reconcile" >> "$log"
echo "verify_t04_ok"
