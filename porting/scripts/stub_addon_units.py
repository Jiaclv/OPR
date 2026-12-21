"""Give the not-yet-started unit files of an addon crate their `defs()` stub.

    python -I stub_addon_units.py <crate dir> <plan json>...

A unit file that still says `STATUS: not started.` and has no `defs()` gets the
skeleton make_addon_units.py writes for new units (files made before the
skeleton had a `defs()`). A file that is being ported (no `not started` line
any more) is left alone.
"""
import json
import os
import sys

crate_dir, plans = sys.argv[1], sys.argv[2:]
for plan_path in plans:
    with open(plan_path, encoding="utf-8") as f:
        plan = json.load(f)
    is_models = plan["kind"] == "models"
    for u in plan["units"]:
        path = os.path.join(crate_dir, "src", u["file"] + ".rs")
        if not os.path.exists(path):
            continue
        with open(path, encoding="utf-8") as f:
            old = f.read()
        if "STATUS: not started." not in old or "fn defs()" in old:
            continue
        if is_models:
            ret = "Vec<std::sync::Arc<dyn odoo_orm::addon::ModelDef>>"
            what = "model classes"
        else:
            ret = "Vec<odoo_http::routing_map::Route>"
            what = "routes"
        new = "\n".join([
            "//! Port of `odoo/addons/%s` (unit %s)." % (u["python"], u["unit"]),
            "//!",
            "//! STATUS: not started.",
            "",
            "/// The %s of this file, in the order of the Python file (empty until" % what,
            "/// the unit is ported).",
            "pub fn defs() -> %s {" % ret,
            "    Vec::new()",
            "}",
            "",
        ])
        with open(path, "w", encoding="utf-8", newline="\n") as f:
            f.write(new)
        print("stub", u["file"])
