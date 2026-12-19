#!/usr/bin/env python3
"""Build the T01.6 entry inventory from reference source + public OpenAPI spec.

Usage: build_entry_inventory.py <reference_src> <openapi.json> <out_csv> <out_summary>
Every row records attribution (stage, module), source and verification design;
rows with an empty stage/module/design are counted as unattributed.
"""
import csv, json, os, re, sys, collections

ref, openapi_path, out_csv, out_summary = sys.argv[1:5]

def first_seg(path):
    segs = [s for s in path.strip("/").split("/") if s]
    if len(segs) >= 3 and segs[0] == "api" and segs[1] == "v3":
        return segs[2]
    return segs[0] if segs else "(root)"

MODULE_BY_SEGMENT = {
    "backlog_buckets": "backlogs", "sprints": "backlogs",
    "budgets": "budgets",
    "cost_entries": "costs", "cost_types": "costs", "hourly_rates": "costs", "time_entries": "costs",
    "documents": "documents",
    "github_pull_requests": "github_integration",
    "job_status": "job_status",
    "meetings": "meeting", "meeting_agenda_items": "meeting", "meeting_outcomes": "meeting",
    "meeting_sections": "meeting", "recurring_meetings": "meeting",
    "storages": "storages", "storage_files": "storages", "project_storages": "storages",
    "file_links": "storages", "oauth_client": "storages",
    "page_links": "wikis", "providers": "wikis",
    "allocatable_principals": "resource_management", "allocatable_work_packages": "resource_management",
}

MODULE_STAGE = {
    "auth_plugins": "T03", "auth_saml": "T03", "ldap_departments": "T03", "ldap_groups": "T03",
    "openid_connect": "T03", "recaptcha": "T03", "two_factor_authentication": "T03",
    "avatars": "T04", "grids": "T04", "my_page": "T04", "overviews": "T04", "reporting": "T04",
    "backlogs": "T05", "boards": "T05", "budgets": "T05", "costs": "T05", "documents": "T05",
    "itsm": "T05", "meeting": "T05", "resource_management": "T05", "wikis": "T05",
    "github_integration": "T06", "gitlab_integration": "T06", "job_status": "T06", "llm": "T06",
    "repositories": "T06", "squashtm_integration": "T06", "storages": "T06", "webhooks": "T06",
    "xls_export": "T06",
    "bim": "T07", "calendar": "T07", "gantt": "T07", "team_planner": "T07",
}

IDENTITY_SEGMENTS = {"users", "groups", "roles", "memberships", "principals", "placeholder_users",
                     "oauth", "shares", "capabilities", "user_preferences"}
INTEGRATION_SEGMENTS = {"attachments", "backups", "storages", "storage_files", "project_storages",
                        "file_links", "oauth_client", "job_status", "render", "repositories",
                        "string_objects", "help_texts"}

def stage_for(seg, method):
    if seg in ("(root)", "openapi.json", "errors", "utilities"):
        return "T02"
    if seg in IDENTITY_SEGMENTS:
        return "T03"
    if seg in INTEGRATION_SEGMENTS:
        return "T06"
    if method.upper() == "GET":
        return "T04"
    return "T05"

def design_for(stage, method, name=""):
    return {
        "T02": "T02 build/discovery/recorded parity against isolated reference",
        "T03": "T03 real identity matrix (admin/member/share/outsider/anonymous) and revocation replay",
        "T04": "T04 recorded read parity on fixture A/B with permissions and data variation",
        "T05": "T05 write/transaction parity with lock version, rollback and reference read-back",
        "T06": "T06 job/file/integration delivery with simulated receiver and retry",
        "T07": "T07 page/admin real-browser flow with save/reject feedback",
        "T08": "T08 clean build/install/upgrade/backup/restore on isolated database",
        "T09": "T09 two-client collab protocol, offline reconnect and persistence",
        "T10": "T10 real browser/Wasm load through target proxy",
    }.get(stage, "")

rows = []
def add(entry_type, method, target, stage, module, source, design, state="tracked"):
    rows.append({
        "id": f"ENT-{len(rows)+1:05d}",
        "entry_type": entry_type,
        "method": method,
        "path_or_action": target,
        "stage": stage,
        "module": module,
        "source": source,
        "verification_design": design,
        "state": state,
    })

# 1. Public API spec operations
spec = json.load(open(openapi_path, encoding="utf-8"))
for path, item in sorted(spec.get("paths", {}).items()):
    seg = first_seg(path)
    module = MODULE_BY_SEGMENT.get(seg, "core")
    for method, op in sorted(item.items()):
        if method.lower() not in ("get", "post", "put", "patch", "delete", "head", "options"):
            continue
        stage = stage_for(seg, method)
        summary = ""
        if isinstance(op, dict):
            summary = (op.get("summary") or op.get("operationId") or "").strip()
        add("api", method.upper(), path, stage, module,
            "openapi_v3.json + reference/src/lib/api/v3",
            design_for(stage, method, summary) + (f" | {summary}" if summary else ""))

# 2. Runtime Rails routes (core + module route files)
route_sources = [(os.path.join(ref, "config", "routes.rb"), "core")]
modules_dir = os.path.join(ref, "modules")
for name in sorted(os.listdir(modules_dir)):
    rp = os.path.join(modules_dir, name, "config", "routes.rb")
    if os.path.isfile(rp):
        route_sources.append((rp, name))
VERB = re.compile(r'^\s*(get|post|patch|put|delete|match|root|mount)\s+["\']?([^"\',]*)')
for path_file, owner in route_sources:
    rel = os.path.relpath(path_file, ref).replace("\\", "/")
    for raw in open(path_file, encoding="utf-8", errors="replace"):
        line = raw.split("#", 1)[0].rstrip()
        m = VERB.match(line)
        if not m:
            continue
        verb, rest = m.group(1).lower(), line.strip()
        target = rest[:160]
        low = target.lower()
        if "/mcp" in low:
            stage, module, etype = "T06", "core", "protocol"
        elif "health" in low or "ok_computer" in low or "/api/docs" in low or "api/v2" in low:
            stage, module, etype = "T02", owner if owner != "core" else "core", "route"
        elif "auth" in low or "oauth" in low or "session" in low or "login" in low or "password" in low or "well-known" in low:
            stage, module, etype = "T03", owner if owner != "core" else "core", "route"
        elif ".well-known" in low or "service-worker" in low or "manifest" in low or "assets" in low:
            stage, module, etype = "T10", owner if owner != "core" else "core", "page"
        else:
            stage, module, etype = "T07", owner, "page"
        add(etype, verb.upper() if verb != "root" else "GET", target, stage, module, rel, design_for(stage, verb))

# 3. Background jobs, mailers, cron, rake tasks
def module_of_path(path):
    norm = path.replace("\\", "/")
    parts = norm.split("/")
    if "modules" in parts:
        i = parts.index("modules")
        if i + 1 < len(parts):
            return parts[i + 1]
    return "core"

workers = os.path.join(ref, "app", "workers")
for root, _dirs, files in os.walk(workers):
    for f in sorted(files):
        if f.endswith(".rb"):
            full = os.path.join(root, f)
            add("job", "JOB", os.path.relpath(full, ref).replace("\\", "/"), "T06", module_of_path(full),
                os.path.relpath(full, ref).replace("\\", "/"), design_for("T06", "JOB"))
cron_file = os.path.join(ref, "config", "initializers", "cronjobs.rb")
if os.path.isfile(cron_file):
    for m in re.finditer(r'"([A-Za-z0-9_:]+Job)"\s*:\s*\{', open(cron_file, encoding="utf-8", errors="replace").read()):
        add("job", "CRON", m.group(1), "T06", "core", "config/initializers/cronjobs.rb", design_for("T06", "CRON"))
mailers = os.path.join(ref, "app", "mailers")
for root, _dirs, files in os.walk(mailers):
    for f in sorted(files):
        if f.endswith(".rb"):
            full = os.path.join(root, f)
            add("mailer", "MAIL", os.path.relpath(full, ref).replace("\\", "/"), "T06", module_of_path(full),
                os.path.relpath(full, ref).replace("\\", "/"), design_for("T06", "MAIL"))
rake_dir = os.path.join(ref, "lib", "tasks")
if os.path.isdir(rake_dir):
    for root, _dirs, files in os.walk(rake_dir):
        for f in sorted(files):
            if f.endswith(".rake"):
                full = os.path.join(root, f)
                add("command", "TASK", os.path.relpath(full, ref).replace("\\", "/"), "T08", module_of_path(full),
                    os.path.relpath(full, ref).replace("\\", "/"), design_for("T08", "TASK"))

# 4. Protocol entries that are mounted outside the OpenAPI spec
add("protocol", "WS", "/hocuspocus (collaboration websocket)", "T09", "core",
    "deploy/reference + extensions/op-blocknote-hocuspocus", design_for("T09", "WS"))
add("protocol", "POST", "/mcp (JSON-RPC tools)", "T06", "core", "config/routes.rb mount API::Mcp", design_for("T06", "POST"))

# 5. Every module registration (34/34)
mod_names = sorted(d for d in os.listdir(modules_dir) if os.path.isdir(os.path.join(modules_dir, d)))
for name in mod_names:
    mstage = MODULE_STAGE.get(name, "T07")
    add("module", "MODULE", f"modules/{name}", mstage, name, f"modules/{name}",
        design_for(mstage, "MODULE") + " | module registration/config/switch/pages or call-level check")

# 6. Infrastructure entries
add("route", "GET", "/ (homescreen)", "T07", "core", "config/routes.rb", design_for("T07", "GET"))
add("route", "GET", "/api/v3/openapi.json", "T02", "core", "lib/api/v3/root.rb", design_for("T02", "GET"))
add("protocol", "GET", "/.well-known/oauth-protected-resource", "T03", "core", "config/routes.rb", design_for("T03", "GET"))
add("protocol", "GET", "/.well-known/oauth-authorization-server", "T03", "core", "config/routes.rb", design_for("T03", "GET"))

# write csv + summary
os.makedirs(os.path.dirname(out_csv), exist_ok=True)
fields = ["id", "entry_type", "method", "path_or_action", "stage", "module", "source", "verification_design", "state"]
with open(out_csv, "w", encoding="utf-8", newline="") as fh:
    w = csv.DictWriter(fh, fieldnames=fields)
    w.writeheader()
    w.writerows(rows)

by_type = collections.Counter(r["entry_type"] for r in rows)
by_stage = collections.Counter(r["stage"] for r in rows)
by_module = collections.Counter(r["module"] for r in rows)
unattributed = [r["id"] for r in rows if not r["stage"].strip() or not r["module"].strip() or not r["verification_design"].strip()]
summary = {
    "spec_version": "v18.0.2",
    "modules_covered": len(mod_names),
    "entries_total": len(rows),
    "by_entry_type": dict(sorted(by_type.items())),
    "by_stage": dict(sorted(by_stage.items())),
    "unattributed": len(unattributed),
    "modules": mod_names,
    "api_paths": len(spec.get("paths", {})),
    "api_operations": sum(by_type.get(k, 0) for k in ("api",)),
}
with open(out_summary, "w", encoding="utf-8", newline="") as fh:
    json.dump(summary, fh, ensure_ascii=False, indent=2)
    fh.write("\n")
print(json.dumps(summary, ensure_ascii=False))
