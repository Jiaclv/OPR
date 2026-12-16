#!/bin/sh
log=/work/evidence/T02/mutation-restored.txt
{
  echo "## command: cargo test --locked -p compat-tests --test statuses s01_collection_for_admin_member_and_second_project_member -- --exact"
  cargo test --locked -p compat-tests --test statuses s01_collection_for_admin_member_and_second_project_member -- --exact
} > "$log" 2>&1
code=$?
echo "exit_code=$code" >> "$log"
echo "restored_exit=$code"
