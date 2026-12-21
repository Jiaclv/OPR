"""Read-only inventory of the symbols of Python files (never imports them).

    python -I symbols.py <root> [--methods] <file> [<file> ...]

Prints, for each file, its line count, its top-level classes and functions
(line ranges), and with --methods the methods of each class. Used to cut the
Odoo source into porting units.
"""
import ast
import os
import sys


def main(argv):
    show_methods = "--methods" in argv
    argv = [a for a in argv if a != "--methods"]
    root, names = argv[1], argv[2:]
    for name in names:
        path = os.path.join(root, name)
        with open(path, encoding="utf-8") as f:
            source = f.read()
        lines = source.count("\n") + 1
        tree = ast.parse(source)
        print("== %s (%d lines)" % (name, lines))
        for node in tree.body:
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                print("  def %s L%d-%d" % (node.name, node.lineno, node.end_lineno))
            elif isinstance(node, ast.ClassDef) and (show_methods or not node.name.startswith("_")):
                bases = ", ".join(ast.unparse(b) for b in node.bases)
                print("  class %s(%s) L%d-%d" % (node.name, bases, node.lineno, node.end_lineno))
                if show_methods:
                    for item in node.body:
                        if isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef)):
                            print("      %s%s L%d-%d" % (
                                "async " if isinstance(item, ast.AsyncFunctionDef) else "",
                                item.name, item.lineno, item.end_lineno))


if __name__ == "__main__":
    main(sys.argv)
