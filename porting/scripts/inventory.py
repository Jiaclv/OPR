"""Build a JSON inventory of the Odoo source tree (read-only, never imports it).

Usage:  python -I inventory.py <odoo_src_root> <out_dir>

<odoo_src_root> is the directory that contains ``odoo/`` (e.g. the extracted
``odoo-20.0+e.20261219`` folder).  Writes ``inventory.json`` and ``inventory.md``.
"""
import ast
import json
import os
import re
import sys
from collections import Counter, OrderedDict

TEXT_EXT = {
    ".py": "py", ".js": "js", ".xml": "xml", ".csv": "csv", ".po": "po",
    ".pot": "pot", ".scss": "scss", ".json": "json", ".sql": "sql",
    ".html": "html", ".txt": "txt", ".md": "md", ".ts": "ts", ".ftl": "ftl",
    ".rst": "rst", ".yml": "yml", ".yaml": "yaml", ".css": "css",
}

_count_cache = {}


def count_lines(path):
    try:
        n = 0
        with open(path, "r", encoding="utf-8", errors="replace") as fh:
            for line in fh:
                if line.strip():
                    n += 1
        return n
    except OSError:
        return 0


def loc(path):
    m = _count_cache.get(path)
    if m is None:
        m = count_lines(path)
        _count_cache[path] = m
    return m


def safe_eval(node, names):
    """Evaluate a restricted AST node to a plain value, or None."""
    if isinstance(node, ast.Constant):
        v = node.value
        return v if isinstance(v, (str, int, float, bool, type(None))) else None
    if isinstance(node, ast.List):
        return [safe_eval(e, names) for e in node.elts]
    if isinstance(node, ast.Tuple):
        return [safe_eval(e, names) for e in node.elts]
    if isinstance(node, ast.Dict):
        out = {}
        for k, v in zip(node.keys, node.values):
            kv = safe_eval(k, names)
            if isinstance(kv, str):
                out[kv] = safe_eval(v, names)
        return out
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Add):
        a = safe_eval(node.left, names)
        b = safe_eval(node.right, names)
        if a is None or b is None:
            return None
        try:
            return a + b
        except TypeError:
            return None
    if isinstance(node, ast.UnaryOp) and isinstance(node.op, ast.USub):
        v = safe_eval(node.operand, names)
        return -v if isinstance(v, (int, float)) else None
    if isinstance(node, ast.Name):
        return names.get(node.id)
    return None


def read_manifest(path):
    """Parse a __manifest__.py without executing it."""
    names = {}
    manifest = {}
    try:
        with open(path, "r", encoding="utf-8", errors="replace") as fh:
            tree = ast.parse(fh.read(), filename=path)
    except (OSError, SyntaxError, ValueError):
        return None, "syntax-error"
    for stmt in tree.body:
        if isinstance(stmt, ast.Assign) and len(stmt.targets) == 1 and isinstance(stmt.targets[0], ast.Name):
            names[stmt.targets[0].id] = safe_eval(stmt.value, names)
        elif isinstance(stmt, ast.AnnAssign) and isinstance(stmt.target, ast.Name):
            names[stmt.target.id] = safe_eval(stmt.value, names) if stmt.value else None
        elif isinstance(stmt, ast.Expr) and isinstance(stmt.value, ast.Dict):
            manifest = safe_eval(stmt.value, names) or {}
        elif isinstance(stmt, ast.Assign) and isinstance(stmt.value, ast.Dict):
            val = safe_eval(stmt.value, names)
            if isinstance(val, dict) and ("name" in val or "depends" in val):
                manifest = val
    if not isinstance(manifest, dict):
        return {}, "no-dict"
    return manifest, None


def classify_py(rel):
    parts = rel.replace("\\", "/").split("/")
    top = parts[0] if len(parts) > 1 else "(root)"
    if top == "tests" or (len(parts) > 1 and parts[-2] == "tests"):
        return "tests"
    if top in ("models", "controllers", "wizard", "wizards", "report", "reports"):
        return top
    return "other"


def scan_addon(path):
    info = OrderedDict()
    manifest, err = read_manifest(os.path.join(path, "__manifest__.py"))
    if manifest is None:
        manifest = {}
    info["manifest_error"] = err
    info["name"] = manifest.get("name")
    info["version"] = manifest.get("version")
    info["depends"] = [d for d in (manifest.get("depends") or []) if isinstance(d, str)]
    info["data"] = manifest.get("data") or []
    info["demo"] = manifest.get("demo") or []
    info["assets"] = manifest.get("assets") or {}
    info["installable"] = manifest.get("installable", True)
    info["application"] = bool(manifest.get("application", False))
    info["license"] = manifest.get("license")
    info["auto_install"] = manifest.get("auto_install")
    info["external_dependencies"] = manifest.get("external_dependencies") or {}
    info["post_init_hook"] = manifest.get("post_init_hook")
    info["pre_init_hook"] = manifest.get("pre_init_hook")
    info["uninstall_hook"] = manifest.get("uninstall_hook")

    by_ext = Counter()
    py_by_class = Counter()
    py_files = []
    nfiles = 0
    for dirpath, dirnames, filenames in os.walk(path):
        dirnames[:] = [d for d in dirnames if d not in ("node_modules", "__pycache__", ".git")]
        for fn in filenames:
            full = os.path.join(dirpath, fn)
            nfiles += 1
            ext = os.path.splitext(fn)[1].lower()
            kind = TEXT_EXT.get(ext)
            if kind is None:
                by_ext["(binary)"] += 1
                continue
            n = loc(full)
            by_ext[kind] += n
            if kind == "py":
                rel = os.path.relpath(full, path)
                cls = classify_py(rel)
                py_by_class[cls] += n
                py_files.append((rel.replace("\\", "/"), n, cls))
    info["nfiles"] = nfiles
    info["loc"] = dict(by_ext)
    info["py_loc_by_class"] = dict(py_by_class)
    py_files.sort(key=lambda t: -t[1])
    info["py_files"] = [{"path": p, "loc": n, "cls": c} for p, n, c in py_files]
    info["py_loc"] = by_ext["py"]
    info["py_loc_no_tests"] = by_ext["py"] - py_by_class["tests"]
    return info


def scan_core(odoo_dir):
    addon_root = os.path.join(odoo_dir, "addons")
    files = []
    for dirpath, dirnames, filenames in os.walk(odoo_dir):
        if os.path.normcase(dirpath).startswith(os.path.normcase(addon_root)):
            dirnames[:] = []
            continue
        dirnames[:] = [d for d in dirnames if d != "__pycache__"]
        for fn in filenames:
            full = os.path.join(dirpath, fn)
            ext = os.path.splitext(fn)[1].lower()
            files.append({
                "path": os.path.relpath(full, odoo_dir).replace("\\", "/"),
                "ext": ext,
                "loc": loc(full) if ext in TEXT_EXT else 0,
            })
    files.sort(key=lambda f: f["path"])
    return files


def main():
    if len(sys.argv) != 3:
        print(__doc__)
        sys.exit(2)
    src_root, out_dir = sys.argv[1], sys.argv[2]
    odoo_dir = os.path.join(src_root, "odoo")
    addon_dir = os.path.join(odoo_dir, "addons")
    if not os.path.isdir(addon_dir):
        sys.exit("not an odoo source root: %s" % src_root)

    core = scan_core(odoo_dir)
    addons = OrderedDict()
    for name in sorted(os.listdir(addon_dir)):
        path = os.path.join(addon_dir, name)
        if os.path.isdir(path):
            addons[name] = scan_addon(path)

    out = {
        "source_root": os.path.abspath(src_root),
        "core": core,
        "addons": addons,
    }
    os.makedirs(out_dir, exist_ok=True)
    with open(os.path.join(out_dir, "inventory.json"), "w", encoding="utf-8") as fh:
        json.dump(out, fh, indent=1, ensure_ascii=False)

    # Markdown summary
    lines = []
    core_loc = sum(f["loc"] for f in core)
    lines.append("# Odoo source inventory\n")
    lines.append("Core (non-addon) files: %d, LOC: %d\n" % (len(core), core_loc))
    lines.append("\n## Core files\n\n| LOC | Path |\n|---:|---|\n")
    for f in sorted(core, key=lambda f: -f["loc"]):
        if f["loc"]:
            lines.append("| %d | %s |\n" % (f["loc"], f["path"]))
    tot = Counter()
    no_manifest = []
    lines.append("\n## Addons\n\n| Addon | py (no tests) | py tests | js | xml | csv | depends |\n|---|---:|---:|---:|---:|---:|---|\n")
    for name, a in sorted(addons.items(), key=lambda kv: -(kv[1]["py_loc_no_tests"] or 0)):
        if a["manifest_error"] == "no-dict" or a["name"] is None:
            no_manifest.append(name)
        for k, v in a["loc"].items():
            tot[k] += v
        deps = ", ".join(a["depends"])
        lines.append("| %s | %d | %d | %d | %d | %d | %s |\n" % (
            name, a["py_loc_no_tests"], a["py_by_class_tests"] if "py_by_class_tests" in a else a["py_loc_by_class"].get("tests", 0),
            a["loc"].get("js", 0), a["loc"].get("xml", 0), a["loc"].get("csv", 0), deps))
    lines.append("\n**Totals:** " + ", ".join("%s=%d" % (k, v) for k, v in tot.most_common()) + "\n")
    lines.append("\nAddons without a readable manifest: %s\n" % ", ".join(no_manifest))
    with open(os.path.join(out_dir, "inventory.md"), "w", encoding="utf-8") as fh:
        fh.write("".join(lines))
    print("core files:", len(core), "core loc:", core_loc)
    print("addons:", len(addons))
    print("totals:", dict(tot.most_common()))
    print("no manifest:", len(no_manifest))


if __name__ == "__main__":
    main()
