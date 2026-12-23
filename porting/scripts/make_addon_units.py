"""Create the unit files of an addon crate from a plan: the skeleton of every
unit file, and the aggregator (`src/models.rs`, `src/controllers.rs` or
`src/tools.rs`) that lists them. Unit files that exist are left alone.

    python -I make_addon_units.py <crate dir> <plan json>

The plan is a JSON object:

    {"kind": "models" | "controllers" | "tools",
     "units": [{"unit": "base-ir-model", "file": "models/ir_model", "python": "base/models/ir_model.py"}]}

`file` is the module file under `src/` (without .rs): one file per porting unit,
verified on its own in the unit crate (`make_unit_crates.ps1`, Crate = the addon
crate, Modules = @('models/ir_model')). The aggregator is rewritten every time:
it is the lead's file, never a worker's.

The `tools` kind is for the plain modules of `<addon>/tools/` (no model
classes, no routes): the skeleton is the header alone and the aggregator only
declares the modules.
"""
import json
import os
import sys

crate_dir, plan_path = sys.argv[1:3]
plan = json.load(open(plan_path, encoding="utf-8"))
kind = plan["kind"]
is_models = kind == "models"
is_tools = kind == "tools"

def skeleton(python, unit):
    """The first content of a unit file: the header and an empty `defs()`, so
    that the real crate compiles (and `c.cmd check -p <crate>` says something)
    from the first unit on."""
    if is_tools:
        return "\n".join([
            "//! Port of `odoo/addons/%s` (unit %s)." % (python, unit),
            "//!",
            "//! STATUS: not started.",
            "",
        ])
    if is_models:
        ret = "Vec<std::sync::Arc<dyn odoo_orm::addon::ModelDef>>"
    else:
        ret = "Vec<odoo_http::routing_map::Route>"
    what = "model classes" if is_models else "routes"
    return "\n".join([
        "//! Port of `odoo/addons/%s` (unit %s)." % (python, unit),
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


for u in plan["units"]:
    path = os.path.join(crate_dir, "src", u["file"] + ".rs")
    if os.path.exists(path):
        continue
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(skeleton(u["python"], u["unit"]))
    print("skeleton", u["file"])

names = [u["file"].split("/")[-1] for u in plan["units"]]


def mod_lines(u_file):
    """The module declaration(s) of one unit file for the aggregator.

    The aggregator is a non-mod-rs file (`src/models.rs`): its nested modules
    live in `src/models/`, so a unit file in another directory (`src/wizard/…`,
    `src/report/…`) needs a `#[path]`, relative to `src/` like any path
    attribute written in `src/models.rs`.
    """
    parts = u_file.split("/")
    own = "tools" if is_tools else "models"
    if len(parts) == 2 and parts[0] in (own, "controllers"):
        return ["pub mod %s;" % parts[-1]]
    return ['#[path = "%s.rs"]' % u_file, "pub mod %s;" % parts[-1]]


decls = [line for u in plan["units"] for line in mod_lines(u["file"])]
if is_tools:
    lines = [
        "//! The tools of the addon (`<addon>/tools/` in Python): plain modules,",
        "//! one per porting unit under `src/tools/`.",
        "",
        "",
    ] + decls
elif is_models:
    lines = [
        "//! The model classes of the addon: one module per porting unit under",
        "//! `src/models/`, each listing its classes with `defs()`.",
        "",
        "use std::sync::Arc;",
        "",
        "use odoo_orm::addon::ModelDef;",
        "",
        "",
    ] + decls + [
        "",
        "/// Every model class of the addon (`ModelDef` implementations, one per",
        "/// Python class; `_inherit` extensions included).",
        "pub fn all() -> Vec<Arc<dyn ModelDef>> {",
        "    let mut all = Vec::new();",
    ] + ["    all.extend(%s::defs());" % n for n in names] + [
        "    all",
        "}",
    ]
else:
    lines = [
        "//! The routes of the addon: one module per porting unit under",
        "//! `src/controllers/`, each listing its routes with `defs()`.",
        "",
        "use odoo_http::routing_map::Route;",
        "",
        "",
    ] + decls + [
        "",
        "/// Every route of the addon (docs/HTTP_DESIGN.md §3).",
        "pub fn defs() -> Vec<Route> {",
        "    let mut routes = Vec::new();",
    ] + ["    routes.extend(%s::defs());" % n for n in names] + [
        "    routes",
        "}",
    ]
agg_path = os.path.join(crate_dir, "src", {"models": "models.rs", "controllers": "controllers.rs", "tools": "tools.rs"}[kind])
with open(agg_path, "w", encoding="utf-8", newline="\n") as f:
    f.write("\n".join(lines) + "\n")
print("aggregator", os.path.relpath(agg_path, crate_dir), len(names), "units")
