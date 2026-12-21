"""Count the `todo!("TODO(port): ...")` markers of a crate by what they wait for.

    python -I count_todos.py <crate src dir> [--lines]

A marker waits for a unit when its text has `(unit <name>)`; otherwise it is
sorted under the first words of the reason. With --lines every marker is
listed (file:line: text).
"""
import os
import re
import sys

root = sys.argv[1]
show = "--lines" in sys.argv
todo = re.compile(r'todo!\(\s*"TODO\(port\): ([^"\n]*)')
rows = []
for dirpath, _, filenames in os.walk(root):
    for fn in filenames:
        if not fn.endswith(".rs"):
            continue
        path = os.path.join(dirpath, fn)
        with open(path, encoding="utf-8", errors="replace") as f:
            for n, line in enumerate(f, 1):
                for m in todo.findall(line):
                    u = re.search(r"\(unit ([A-Za-z0-9_\-]+)", m)
                    key = "unit " + u.group(1) if u else re.sub(r"\d+", "N", m.split(":")[-1].strip())[:60]
                    rows.append((key, os.path.relpath(path, root).replace("\\", "/"), n, m))
counts = {}
for key, _, _, _ in rows:
    counts[key] = counts.get(key, 0) + 1
for key, count in sorted(counts.items(), key=lambda kv: -kv[1]):
    print("%4d  %s" % (count, key))
print("total", len(rows))
if show:
    for key, path, n, m in sorted(rows):
        print("%s:%d: [%s] %s" % (path, n, key, m))
