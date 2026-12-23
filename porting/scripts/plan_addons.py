"""Make the unit plans of addons from the Python source tree (porting/plans/*.json).

    python -I plan_addons.py <source root> <repo root> [--stats]
                                [--only a,b] [--top N] [--max-lines 1500]
                                [--kinds models,controllers,tools]

<source root> is the directory that holds `odoo/addons/*/__manifest__.py`. For
every selected addon this writes

    porting/plans/<addon>.json              (kind "models": models/, wizard/, report/)
    porting/plans/<addon>-controllers.json  (kind "controllers": controllers/)
    porting/plans/<addon>-tools.json        (kind "tools": tools/ and the plain
                                            modules at the root of the addon,
                                            one unit per file)
    porting/plans/<addon>-hooks.json        (kind "hooks": __init__.py, when it
                                            holds more than imports)

in the format make_addon_units.py reads (see there). One unit = one Python
file; a file longer than --max-lines is split at top-level class boundaries
into parts (a class longer than the limit is split at its methods: the first
part keeps the class definition and its first methods, the next parts are pure
extensions, as in porting/plans/ADDON_BRIEF.md). Every unit lists its Python
line range in `python`.

--stats prints the size of every addon and how many addons depend on it
(the order in which they are planned by --top), and writes nothing. --top N
selects the N addons with the most dependents that have no plan yet.
"""
import argparse
import ast
import json
import os
import re
import sys

MODEL_DIRS = ("models", "wizard", "report")
SKIP_DIRS = ("tests", "static", "data", "views", "security", "demo", "i18n", "wizards")
PREFIX = {"models": "mdl", "wizard": "wiz", "report": "rep", "controllers": "ctl", "tools": "tls"}
KINDS = ("models", "controllers", "tools", "hooks")
# Plain modules that join the unit of the file that uses them: a unit crate
# compiles only its own files, so a module and its user can only be verified
# together (the plan then lists several files for one unit; they reference each
# other with their crate paths, `crate::tools::<name>` or `crate::<name>`).
COMPANIONS = {
    # jwt.py is imported by web_push.py
    "mail": {"jwt": "web_push"},
    # websocket.py, bus_dispatcher.py and the tools import each other: one unit
    "bus": {name: "websocket" for name in (
        "websocket_protocol", "session_helpers", "bus_dispatcher", "orjson", "misc", "notifications")},
}


def slug(name):
    return re.sub(r"\W", "_", name)


def read_manifest(path):
    with open(path, encoding="utf-8") as f:
        tree = ast.parse(f.read(), filename=path)
    if not tree.body or not isinstance(tree.body[0], ast.Expr):
        raise ValueError("no expression")
    return ast.literal_eval(tree.body[0].value)


def py_files(directory):
    """The .py files of a Python package directory, tests and __init__ left out,
    subdirectories included (their files are flattened with a `dir_` prefix)."""
    found = []
    if not os.path.isdir(directory):
        return found
    for dirpath, dirnames, filenames in os.walk(directory):
        dirnames[:] = sorted(d for d in dirnames if d not in SKIP_DIRS and not d.startswith("."))
        for fn in sorted(filenames):
            if not fn.endswith(".py") or fn == "__init__.py":
                continue
            if is_test_file(fn):
                continue
            rel = os.path.relpath(os.path.join(dirpath, fn), directory).replace("\\", "/")
            found.append(rel[:-3])  # e.g. "account_move" or "chart_template/generate"
    return found


def is_test_file(fn):
    return bool(re.match(r"tests?_", fn) or re.search(r"_tests?\.py$", fn))


def line_count(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        return sum(1 for _ in f)


def init_nodes(path, manifest):
    """The top-level statements of an addon's __init__.py that are neither
    imports nor docstrings, as short descriptions ("def post_init@9
    (post_init_hook)", "Expr@7")."""
    with open(path, encoding="utf-8") as f:
        tree = ast.parse(f.read(), filename=path)
    named = {v: k for k, v in (manifest or {}).items() if k.endswith("_hook") and isinstance(v, str)}
    out = []
    for node in tree.body:
        if isinstance(node, (ast.Import, ast.ImportFrom)):
            continue
        if isinstance(node, ast.Expr) and isinstance(node.value, ast.Constant) and isinstance(node.value.value, str):
            continue
        if isinstance(node, ast.FunctionDef):
            out.append("def %s@%d (%s)" % (node.name, node.lineno, named.get(node.name, "helper")))
        else:
            out.append("%s@%d" % (type(node).__name__, node.lineno))
    return out


def spans(path):
    """[(start, end)] of the top-level classes and functions of a Python file,
    and the module-level header (the lines before the first of them)."""
    with open(path, encoding="utf-8") as f:
        tree = ast.parse(f.read(), filename=path)
    out = []
    for node in tree.body:
        start = min([node.lineno] + [d.lineno for d in getattr(node, "decorator_list", [])])
        out.append((start, node.end_lineno))
    return out


def class_method_spans(path, start, end):
    """[(start, end)] of the direct methods of the top-level class at start..end."""
    with open(path, encoding="utf-8") as f:
        tree = ast.parse(f.read(), filename=path)
    for node in tree.body:
        if node.lineno == start and isinstance(node, ast.ClassDef):
            out = []
            for sub in node.body:
                if isinstance(sub, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    s = min([sub.lineno] + [d.lineno for d in sub.decorator_list])
                    out.append((s, sub.end_lineno))
            return out
    return []


def parts_of(path, max_lines):
    """[(first, last)] line ranges covering the whole file, each at most about
    max_lines lines, cut between top-level definitions (or between the methods
    of one big class)."""
    total = line_count(path)
    if total <= max_lines:
        return [(1, total)]
    sp = spans(path)
    if not sp:
        return [(1, total)]
    # the header (imports, module constants) stays with the first part
    header_end = sp[0][0] - 1
    ranges = []  # (start, end, is_class)
    for start, end in sp:
        ranges.append((start, end, True))
    # greedy packing of definitions; an oversized class is cut at its methods
    pieces = []  # (start, end)
    for start, end, _ in ranges:
        if end - start + 1 <= max_lines:
            pieces.append((start, end))
            continue
        methods = class_method_spans(path, start, end)
        if not methods:
            pieces.append((start, end))
            continue
        # class header up to its first method goes with the first method piece
        head = (start, methods[0][0] - 1)
        cur_start = start
        cur_end = head[1]
        for m_start, m_end in methods:
            if cur_end - cur_start + 1 + (m_end - m_start + 1) > max_lines and cur_end > head[1]:
                pieces.append((cur_start, cur_end))
                cur_start = m_start
                cur_end = m_end
            else:
                cur_end = m_end
        pieces.append((cur_start, cur_end))
    # pack the pieces into parts of at most max_lines (the header joins the first)
    out = []
    cur_start, cur_end = 1, header_end
    for start, end in pieces:
        if cur_end - cur_start + 1 + (end - start + 1) > max_lines and cur_end > header_end:
            out.append((cur_start, cur_end))
            cur_start = start
        cur_end = end
    out.append((cur_start, total))
    return out


def addon_units(source_root, addon, max_lines, manifest=None):
    """({"models": [units], "controllers": [units], "tools": [units],
    "hooks": [units]}, line counts) of one addon.

    Small files of a directory are packed into one unit (up to max_lines lines
    together, in alphabetical order); a file of its own is split into parts
    when it is longer than max_lines.
    """
    addon_dir = os.path.join(source_root, addon)
    result = {"models": [], "controllers": [], "tools": [], "hooks": []}
    sizes = {}
    stems = {}
    for kind in ("models", "controllers"):
        dirs = MODEL_DIRS if kind == "models" else ("controllers",)
        for d in dirs:
            files = py_files(os.path.join(addon_dir, d))
            infos = [(f, line_count(os.path.join(addon_dir, d, f + ".py"))) for f in files]
            sizes[d] = sum(n for _, n in infos)
            groups, current, current_lines = [], [], 0
            for f, n in infos:
                if n > max_lines:
                    if current:
                        groups.append(current)
                        current, current_lines = [], 0
                    groups.append([f])
                    continue
                if current and current_lines + n > max_lines:
                    groups.append(current)
                    current, current_lines = [], 0
                current.append(f)
                current_lines += n
            if current:
                groups.append(current)
            for group in groups:
                first = group[0]
                path = os.path.join(addon_dir, d, first + ".py")
                if len(group) == 1:
                    try:
                        ranges = parts_of(path, max_lines)
                    except SyntaxError:
                        ranges = [(1, infos[[f for f, _ in infos].index(first)][1])]
                else:
                    ranges = [(1, line_count(path))]
                base = first.replace("/", "_")
                # the module name (file stem) must be unique in the aggregator
                stem = base
                if stem in stems and stems[stem] != d:
                    stem = "%s_%s" % (d, base)
                stems[stem] = d
                if len(group) == 1:
                    where = "%s/%s/%s.py" % (addon, d, first)
                else:
                    where = "%s/%s: %s" % (addon, d, ", ".join("%s.py (%d)" % (f, n) for f, n in infos if f in group))
                prefix = PREFIX[d]
                for i, (first_line, last_line) in enumerate(ranges):
                    suffix = "" if i == 0 else "_%d" % (i + 1)
                    unit = "%s-%s-%s%s" % (slug(addon), prefix, stem, suffix)
                    python = where if len(ranges) == 1 else "%s L%d-%d" % (where, first_line, last_line)
                    result[kind].append({
                        "unit": unit,
                        "file": "%s/%s%s" % (d, stem, suffix),
                        "python": python,
                    })
    # tools/: plain modules, one unit per Python file whatever its size (each
    # file is imported on its own as `<addon>.tools.<name>`, so the port keeps
    # one Rust file per Python file); only a file over max_lines is split
    def plain_units(prefix_dir, f, path, where):
        n = line_count(path)
        key = prefix_dir or "root"
        sizes[key] = sizes.get(key, 0) + n
        try:
            ranges = parts_of(path, max_lines) if n > max_lines else [(1, n)]
        except SyntaxError:
            ranges = [(1, n)]
        stem = f.replace("/", "_")
        owner = COMPANIONS.get(addon, {}).get(stem)
        if owner and len(ranges) == 1:
            result["tools"].append({
                "unit": "%s-tls-%s" % (slug(addon), owner),
                "file": stem if prefix_dir is None else "%s/%s" % (prefix_dir, stem),
                "python": "%s (imported by %s.py: ported and verified in the unit of that file)" % (where, owner),
            })
            return
        for i, (first_line, last_line) in enumerate(ranges):
            suffix = "" if i == 0 else "_%d" % (i + 1)
            python = where if len(ranges) == 1 else "%s L%d-%d" % (where, first_line, last_line)
            result["tools"].append({
                "unit": "%s-tls-%s%s" % (slug(addon), stem, suffix),
                "file": stem + suffix if prefix_dir is None else "%s/%s%s" % (prefix_dir, stem, suffix),
                "python": python,
            })

    d = "tools"
    for f in py_files(os.path.join(addon_dir, d)):
        plain_units(d, f, os.path.join(addon_dir, d, f + ".py"), "%s/%s/%s.py" % (addon, d, f))
    # the plain modules at the root of the addon (`web/icons.py`,
    # `bus/websocket.py`, ...): same, the Rust file keeps its place (`src/<name>.rs`)
    for fn in sorted(os.listdir(addon_dir)):
        if not fn.endswith(".py") or fn in ("__init__.py", "__manifest__.py") or is_test_file(fn):
            continue
        path = os.path.join(addon_dir, fn)
        if os.path.isfile(path):
            plain_units(None, fn[:-3], path, "%s/%s" % (addon, fn))
    # the hooks (and any other statement) of __init__.py
    init_path = os.path.join(addon_dir, "__init__.py")
    if os.path.isfile(init_path):
        try:
            nodes = init_nodes(init_path, manifest)
        except SyntaxError:
            nodes = []
        if nodes:
            result["hooks"].append({
                "unit": "%s-hooks" % slug(addon),
                "file": "hooks",
                "python": "%s/__init__.py: %s" % (addon, "; ".join(nodes)),
            })
    return result, sizes


def main(argv):
    parser = argparse.ArgumentParser()
    parser.add_argument("source_root")
    parser.add_argument("repo_root")
    parser.add_argument("--stats", action="store_true")
    parser.add_argument("--only", default="")
    parser.add_argument("--top", type=int, default=0)
    parser.add_argument("--max-lines", type=int, default=1500)
    parser.add_argument("--kinds", default=",".join(KINDS),
                        help="the plans to write (default: all four kinds)")
    args = parser.parse_args(argv[1:])
    kinds = tuple(k for k in args.kinds.split(",") if k)
    for k in kinds:
        if k not in KINDS:
            raise SystemExit("unknown kind %r (one of %s)" % (k, ", ".join(KINDS)))

    addons_root = os.path.join(args.source_root, "odoo", "addons")
    plans_dir = os.path.join(args.repo_root, "porting", "plans")
    addons = sorted(d for d in os.listdir(addons_root)
                    if os.path.isfile(os.path.join(addons_root, d, "__manifest__.py")))
    dependents = {}
    manifests = {}
    for addon in addons:
        try:
            manifest = read_manifest(os.path.join(addons_root, addon, "__manifest__.py"))
        except Exception:
            manifest = {}
        manifests[addon] = manifest
        for dep in manifest.get("depends") or []:
            if isinstance(dep, str):
                dependents[dep] = dependents.get(dep, 0) + 1

    rows = []
    for addon in addons:
        units, sizes = addon_units(addons_root, addon, args.max_lines, manifests[addon])
        # the root modules are counted with the tools
        sizes["tools"] = sizes.get("tools", 0) + sizes.pop("root", 0)
        total = sum(sizes.values())
        rows.append((addon, dependents.get(addon, 0), total, sizes, units))

    if args.stats:
        rows.sort(key=lambda r: (-r[1], r[0]))
        print("%-32s %5s %8s %8s %7s %7s %7s %5s %5s" % (
            "addon", "deps", "lines", "models", "wizard", "report", "ctl", "tools", "units"))
        grand = 0
        grand_units = 0
        for addon, deps, total, sizes, units in rows:
            n = sum(len(units[k]) for k in KINDS)
            grand += total
            grand_units += n
            print("%-32s %5d %8d %8d %7d %7d %7d %5d %5d" % (
                addon, deps, total, sizes.get("models", 0), sizes.get("wizard", 0),
                sizes.get("report", 0), sizes.get("controllers", 0), sizes.get("tools", 0), n))
        print("TOTAL lines: %d in %d addons, %d units" % (grand, len(rows), grand_units))
        return 0

    def has_plan(addon):
        return any(os.path.exists(os.path.join(plans_dir, n))
                   for n in (addon + ".json", addon + "-controllers.json"))

    if args.only:
        selected = [a for a in args.only.split(",") if a]
        for a in selected:
            if a not in addons:
                raise SystemExit("unknown addon %r" % a)
    elif args.top:
        ordered = sorted(rows, key=lambda r: (-r[1], r[0]))
        selected = [r[0] for r in ordered if not has_plan(r[0])][:args.top]
    else:
        selected = [a for a in addons if not has_plan(a)]
    if not selected:
        print("nothing selected")
        return 0

    written = 0
    for addon, _, _, _, units in rows:
        if addon not in selected:
            continue
        both = bool(units["models"]) and bool(units["controllers"])
        for kind in kinds:
            if not units[kind]:
                continue
            name = addon + ".json" if (kind == "models" and not both) else "%s-%s.json" % (addon, kind)
            plan = {"addon": addon, "kind": kind, "units": units[kind]}
            path = os.path.join(plans_dir, name)
            with open(path, "w", encoding="utf-8", newline="\n") as f:
                json.dump(plan, f, indent=1, ensure_ascii=True)
                f.write("\n")
            written += 1
            print("%s: %d units" % (name, len(units[kind])))
    print("%d plans written" % written)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
