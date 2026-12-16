#!/bin/sh
set -e
log=/work/evidence/T02/cargo-verification.txt
{
  echo "## cargo fmt --check"
  cargo fmt --all -- --check
  echo "## cargo clippy"
  cargo clippy --workspace --all-targets --locked -- -D warnings
  echo "## test discovery"
  cargo test --locked -p compat-tests --test statuses -- --list
  echo "## cargo test workspace"
  cargo test --workspace --locked
} > "$log" 2>&1
echo "verify_ok"
