#!/bin/sh
log=/work/evidence/T02/mutation-failure.txt
{
  echo "## command: cargo test --locked -p compat-tests --test statuses s01_collection_for_admin_member_and_second_project_member -- --exact"
  echo "## env: OPRS_COMPAT_REFERENCE_DIR=/work/.data/mutation/reference"
  cargo test --locked -p compat-tests --test statuses s01_collection_for_admin_member_and_second_project_member -- --exact
} > "$log" 2>&1
code=$?
echo "exit_code=$code" >> "$log"
echo "mutation_exit=$code"
