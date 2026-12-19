#!/usr/bin/env python3
"""Write evidence/T0x/acceptance.json from inventory CSV and reconcile log.

Usage: write_acceptance.py <repo> <stage> <discovery.log> <reconcile.log>
The inventory CSV must already be staged (git index) to compute inventoryVersion.
"""
import csv, json, re, subprocess, sys, os
repo, stage, disc_path, rec_path = sys.argv[1:5]
inventory = f"evidence/inventory/{stage}.csv"
version = subprocess.check_output(["git", "-C", repo, "rev-parse", ":" + inventory], text=True).strip()
rows = list(csv.DictReader(open(os.path.join(repo, inventory), encoding="utf-8")))
required = len(rows)
passed = sum(1 for r in rows if (r.get("result") or "").strip() == "passed")
def count(result):
    return sum(1 for r in rows if (r.get("result") or "").strip().lower() == result)
reconcile_text = open(rec_path, encoding="utf-8", errors="replace").read()
m = re.search(r"discovered_targets=(\d+) discovered_tests=(\d+) executed_targets=(\d+) executed_tests=(\d+) passed=(\d+) failed=(\d+) ignored=(\d+)", reconcile_text)
if not m:
    raise SystemExit("reconcile summary not found: " + reconcile_text[:400])
dt, discovered, et, executed, rpass, rfail, rignored = map(int, m.groups())
ok = ("reconcile_ok" in reconcile_text) and dt == et and discovered == executed == rpass and rfail == 0 and rignored == 0
report = {
    "stage": stage,
    "inventoryVersion": version,
    "status": "passed" if ok and required > 0 and passed == required else "pending",
    "required": required,
    "passed": passed,
    "partial": count("partial") + count("部分实现") + count("部分"),
    "failed": count("failed") + count("失败"),
    "skipped": count("skipped") + count("跳过"),
    "blocked": count("blocked") + count("阻塞"),
    "unverified": count("unverified") + count("待验证") + count("未验证"),
    "unexplained": count("unexplained"),
    "expectedTests": discovered,
    "executedTests": executed,
}
out = os.path.join(repo, "evidence", stage, "acceptance.json")
with open(out, "w", encoding="utf-8", newline="") as fh:
    json.dump(report, fh, ensure_ascii=False, indent=2)
    fh.write("\n")
print(json.dumps(report, ensure_ascii=False))
