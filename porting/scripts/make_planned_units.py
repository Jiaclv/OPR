"""Run make_addon_units.py for every plan of a directory.

    python -I make_planned_units.py <repo root> [plan json ...]

For each plan (the given ones, or every porting/plans/*.json) this runs
make_addon_units.py on the addon crate the plan names: the skeleton of every
unit file that does not exist yet and the aggregator. A plan whose crate
directory does not exist is reported and skipped.
"""
import json
import os
import subprocess
import sys

repo = sys.argv[1]
plans = sys.argv[2:]
plans_dir = os.path.join(repo, "porting", "plans")
if not plans:
    plans = sorted(os.path.join(plans_dir, n) for n in os.listdir(plans_dir) if n.endswith(".json"))
script = os.path.join(repo, "porting", "scripts", "make_addon_units.py")
for plan in plans:
    with open(plan, encoding="utf-8") as f:
        addon = json.load(f)["addon"]
    crate = os.path.join(repo, "crates", "addons", addon)
    if not os.path.isdir(crate):
        print("SKIP %s: no crate crates/addons/%s" % (os.path.basename(plan), addon))
        continue
    out = subprocess.run([sys.executable, "-I", script, crate, plan], capture_output=True, text=True)
    tail = [line for line in out.stdout.splitlines() if line.startswith("aggregator")]
    print("%s: rc=%d %s" % (os.path.basename(plan), out.returncode, " | ".join(tail)))
    if out.returncode != 0:
        sys.stdout.write(out.stderr)
        sys.exit(1)
