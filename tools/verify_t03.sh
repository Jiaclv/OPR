#!/bin/sh
set -e
log=/work/evidence/T03/cargo-verification.txt
{
  echo "## cargo fmt --check"
  cargo fmt --all -- --check
  echo "## cargo clippy"
  cargo clippy --workspace --all-targets --locked -- -D warnings
  echo "## statuses test discovery"
  cargo test --locked -p compat-tests --test statuses -- --list
  echo "## auth test discovery"
  cargo test --locked -p compat-tests --test auth -- --list
  echo "## login test discovery"
  cargo test --locked -p compat-tests --test login -- --list
  echo "## cargo test workspace"
  cargo test --workspace --locked
} > "$log" 2>&1
echo "verify_t03_ok"
