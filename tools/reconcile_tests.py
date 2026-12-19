#!/usr/bin/env python3
"""Reconcile cargo test discovery (--list) against an execution run.

Usage: reconcile_tests.py <discovery.log> <execution.log>

Every discovered test target and test name must be executed with the same
name, and no test may be ignored or failed. Prints a machine-checkable
summary and exits non-zero on any mismatch so no test is silently omitted.
"""
import re
import sys

RUNNING = re.compile(r"^\s*Running\s+(?:unittests\s+)?(\S+)\s+\(.*\)$")
RUNNING_BIN = re.compile(r"^\s*Running\s+(?:unittests\s+)?(\S+)\s+\(.*\)$")
DISCOVERY_TEST = re.compile(r"^([^\s].*): test$")
EXEC_TEST = re.compile(r"^test (.+) \.\.\. (ok|FAILED|ignored)(?:.*)$")
SUMMARY = re.compile(r"^test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; (\d+) filtered out")


def binary_key(line):
    # Unittests use the crate source path, integration tests use tests/<name>.rs
    return line.strip()


def parse_discovery(path):
    targets = {}
    current = None
    for raw in open(path, encoding="utf-8", errors="replace"):
        line = raw.rstrip("\n")
        m = RUNNING.match(line)
        if m:
            current = m.group(1)
            targets.setdefault(current, [])
            continue
        m = DISCOVERY_TEST.match(line)
        if m and current is not None:
            targets[current].append(m.group(1))
    return targets


def parse_execution(path):
    executed = {}
    statuses = {}
    summaries = []
    current = None
    for raw in open(path, encoding="utf-8", errors="replace"):
        line = raw.rstrip("\n")
        m = RUNNING.match(line)
        if m:
            current = m.group(1)
            executed.setdefault(current, [])
            continue
        m = EXEC_TEST.match(line)
        if m and current is not None:
            executed[current].append(m.group(1))
            statuses.setdefault(current, {})[m.group(1)] = m.group(2)
            continue
        m = SUMMARY.match(line)
        if m:
            summaries.append((int(m.group(2)), int(m.group(3)), int(m.group(4))))
    return executed, statuses, summaries


def main():
    if len(sys.argv) != 3:
        print("usage: reconcile_tests.py <discovery.log> <execution.log>", file=sys.stderr)
        return 2
    discovered = parse_discovery(sys.argv[1])
    executed, statuses, summaries = parse_execution(sys.argv[2])
    errors = []
    for target in sorted(set(discovered) | set(executed)):
        d = discovered.get(target)
        e = executed.get(target)
        if d is None:
            errors.append(f"target executed but not discovered: {target}")
            continue
        if e is None:
            errors.append(f"target discovered but not executed: {target} ({len(d)} tests)")
            continue
        if sorted(d) != sorted(e):
            missing = sorted(set(d) - set(e))
            extra = sorted(set(e) - set(d))
            if missing:
                errors.append(f"{target}: discovered but not executed: {missing[:5]} ({len(missing)} total)")
            if extra:
                errors.append(f"{target}: executed but not discovered: {extra[:5]} ({len(extra)} total)")
    total_discovered = sum(len(v) for v in discovered.values())
    total_executed = sum(len(v) for v in executed.values())
    passed = sum(1 for t in statuses.values() for s in t.values() if s == "ok")
    failed = sum(1 for t in statuses.values() for s in t.values() if s == "FAILED")
    ignored = sum(1 for t in statuses.values() for s in t.values() if s == "ignored")
    for target, items in statuses.items():
        for name, status in items.items():
            if status != "ok":
                errors.append(f"{target}: {name} {status}")
    summary_passed = sum(s[0] for s in summaries)
    summary_failed = sum(s[1] for s in summaries)
    summary_ignored = sum(s[2] for s in summaries)
    if summary_passed != total_executed:
        errors.append(f"summary passed {summary_passed} != executed test lines {total_executed}")
    if summary_failed or summary_ignored:
        errors.append(f"summary reports failed={summary_failed} ignored={summary_ignored}")
    print(
        f"discovered_targets={len(discovered)} discovered_tests={total_discovered} "
        f"executed_targets={len(executed)} executed_tests={total_executed} "
        f"passed={passed} failed={failed} ignored={ignored}"
    )
    for error in errors:
        print("ERROR: " + error)
    if errors:
        print("reconcile_failed")
        return 1
    print("reconcile_ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
