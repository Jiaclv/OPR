"""Create the unit files of an addon crate from a plan: the skeleton of every
unit file, the aggregator that lists them (`src/models.rs`, `src/controllers.rs`
or `src/tools.rs`) and the `lib.rs` lines that declare them. Unit files that
exist are left alone; in `lib.rs` only missing lines are added.

    python -I make_addon_units.py <crate dir> <plan json>

The plan is a JSON object:

    {"kind": "models" | "controllers" | "tools" | "hooks",
     "units": [{"unit": "base-ir-model", "file": "models/ir_model", "python": "base/models/ir_model.py"}]}

`file` is the module file under `src/` (without .rs): one file per porting unit,
verified on its own in the unit crate (`make_unit_crates.ps1`, Crate = the addon
crate, Modules = @('models/ir_model')). The aggregator is rewritten every time:
it is the lead's file, never a worker's.

The `tools` kind is for the plain modules of the addon (no model classes, no
routes): the files of `<addon>/tools/` (`file` = `tools/<name>`, listed in the
`src/tools.rs` aggregator) and the modules at its root (`file` = `<name>`, e.g.
`web/icons.py`, declared in `lib.rs`). The skeleton is the header alone.

The `hooks` kind is the `__init__.py` of the addon (`file` = `hooks`): the
skeleton answers `AddonHooks::default()` and `lib.rs` hands it to the `AddonDef`.
"""
import json
import os
import re
import sys

crate_dir, plan_path = sys.argv[1:3]
plan = json.load(open(plan_path, encoding="utf-8"))
kind = plan["kind"]
is_models = kind == "models"
is_tools = kind == "tools"
is_hooks = kind == "hooks"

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
    if is_hooks:
        return "\n".join([
            "//! Port of the hooks of `odoo/addons/%s` (unit %s)." % (python, unit),
            "//!",
            "//! STATUS: not started.",
            "",
            "use odoo_orm::addon::AddonHooks;",
            "",
            "/// The lifecycle hooks the manifest of the addon names (`pre_init_hook`,",
            "/// `post_init_hook`, `uninstall_hook`); `None` where it names none.",
            "pub fn hooks() -> AddonHooks {",
            "    AddonHooks::default()",
            "}",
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

# a module named after a Rust keyword (sale/const.py) is declared as a raw identifier
KEYWORDS = frozenset(
    "as break const continue crate else enum extern false fn for if impl in let loop match mod move "
    "mut pub ref return static struct trait true type unsafe use where while async await dyn abstract "
    "become box do final macro override priv typeof unsized virtual yield try gen".split())


def rust_mod(name):
    return "r#" + name if name in KEYWORDS else name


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
        return ["pub mod %s;" % rust_mod(parts[-1])]
    return ['#[path = "%s.rs"]' % u_file, "pub mod %s;" % rust_mod(parts[-1])]


lib_path = os.path.join(crate_dir, "src", "lib.rs")


def wire_lib(decls, comment=None):
    """Add to lib.rs the module declarations it does not have yet (a module is
    looked up by name, `pub mod x;` and `mod x;` alike): lines are only added."""
    with open(lib_path, encoding="utf-8") as f:
        lib = f.read()
    missing = [d for d in decls if not re.search(r"^\s*(pub\s+)?mod\s+%s\s*;" % re.escape(d.split()[-1][:-1]), lib, re.M)]
    if not missing:
        return
    block = [""] + ([comment] if comment else []) + missing
    with open(lib_path, "w", encoding="utf-8", newline="\n") as f:
        f.write(lib.rstrip("\n") + "\n" + "\n".join(block) + "\n")
    print("lib.rs +%s" % ", ".join(missing))


if is_hooks:
    wire_lib(["mod hooks;"], "/// The lifecycle hooks of the addon (`__init__.py` in Python).")
    with open(lib_path, encoding="utf-8") as f:
        lib = f.read()
    new = lib.replace("hooks: AddonHooks::default(),", "hooks: hooks::hooks(),")
    # the scaffold's import of AddonHooks is unused once the hooks come from the module
    use_all = "use odoo_orm::addon::{AddonDef, AddonHooks, Manifest};"
    if use_all in new and "AddonHooks" not in new.replace(use_all, ""):
        new = new.replace(use_all, "use odoo_orm::addon::{AddonDef, Manifest};")
    if "hooks: hooks::hooks()," not in new:
        print("WARNING: lib.rs has no `hooks: AddonHooks::default(),` — wire hooks::hooks() by hand")
    if new != lib:
        with open(lib_path, "w", encoding="utf-8", newline="\n") as f:
            f.write(new)
        print("lib.rs hooks::hooks()")
elif is_models or kind == "controllers":
    decls = [line for u in plan["units"] for line in mod_lines(u["file"])]
    if is_models:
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
        agg = "models.rs"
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
        agg = "controllers.rs"
    with open(os.path.join(crate_dir, "src", agg), "w", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(lines) + "\n")
    print("aggregator", agg, len(names), "units")
else:
    own = [u for u in plan["units"] if u["file"].startswith("tools/")]
    top = [u for u in plan["units"] if "/" not in u["file"]]
    if own:
        lines = [
            "//! The tools of the addon (`<addon>/tools/` in Python): plain modules,",
            "//! one per porting unit under `src/tools/`.",
            "",
            "",
        ] + [line for u in own for line in mod_lines(u["file"])]
        with open(os.path.join(crate_dir, "src", "tools.rs"), "w", encoding="utf-8", newline="\n") as f:
            f.write("\n".join(lines) + "\n")
        print("aggregator tools.rs", len(own), "units")
        wire_lib(["pub mod tools;"], "/// The tools of the addon (`<addon>/tools/*.py` in Python): plain modules.")
    if top:
        wire_lib(["pub mod %s;" % rust_mod(u["file"].split("/")[-1]) for u in top],
                 "/// The plain modules at the root of the addon (`<addon>/<name>.py` in Python).")
