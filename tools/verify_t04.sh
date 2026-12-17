#!/bin/sh
set -e
if [ -f /work/.data/fixture_database_url ]; then
  OPRS_TEST_DATABASE_T04=$(cat /work/.data/fixture_database_url)
  export OPRS_TEST_DATABASE_T04
fi
log=/work/evidence/T04/cargo-verification.txt
{
  echo "## cargo fmt --check"
  cargo fmt --all -- --check
  echo "## cargo clippy"
  cargo clippy --workspace --all-targets --locked -- -D warnings
  for test_file in /work/crates/compat-tests/tests/*.rs; do
    test_name=$(basename "$test_file" .rs)
    echo "## $test_name test discovery"
    cargo test --locked -p compat-tests --test "$test_name" -- --list
  done
echo "## cargo test workspace"
  cargo test --workspace --locked
} > "$log" 2>&1
echo "verify_t04_ok"
