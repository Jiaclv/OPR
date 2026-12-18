import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters=None, sort=None, extra=""):
    parts = []
    if extra:
        parts.append(extra)
    if filters is not None:
        parts.append("filters=" + enc(filters))
    if sort is not None:
        parts.append("sortBy=" + enc(sort))
    return "/api/v3/views" + ("?" + "&".join(parts) if parts else "")

CASES = [
    ("views_f_project_eq1", path(f("project", "=", ["1"])), ADMIN),
    ("views_f_project_id_camel_eq1", path(f("projectId", "=", ["1"])), ADMIN),
    ("views_f_project_id_snake_eq1", path(f("project_id", "=", ["1"])), ADMIN),
    ("views_f_project_eq2", path(f("project", "=", ["2"])), ADMIN),
    ("views_f_project_not1", path(f("project", "!", ["1"])), ADMIN),
    ("views_f_project_any", path(f("project", "*", [""])), ADMIN),
    ("views_f_project_none", path(f("project", "!*", [""])), ADMIN),
    ("views_f_project_minus1", path(f("project", "=", ["-1"])), ADMIN),
    ("views_f_project_minus1_not", path(f("project", "!", ["-1"])), ADMIN),
    ("views_f_project_invalid_abc", path(f("project", "=", ["abc"])), ADMIN),
    ("views_f_project_blank", path(f("project", "=", [""])), ADMIN),
    ("views_f_project_empty", path(f("project", "=", [])), ADMIN),
    ("views_f_project_bad_op", path(f("project", "~", ["1"])), ADMIN),
    ("views_f_project_dup", path(f("project", "=", ["1", "1"])), ADMIN),
    ("views_f_project_multi", path(f("project", "=", ["1", "2"])), ADMIN),
    ("views_f_project_not_multi", path(f("project", "!", ["1", "2"])), ADMIN),
    ("views_f_project_star_abc", path(f("project", "*", ["abc"])), ADMIN),
    ("views_f_project_star_blank", path(f("project", "*", [""])), ADMIN),
    ("views_f_type_eq_gantt", path(f("type", "=", ["Views::Gantt"])), ADMIN),
    ("views_f_type_eq_wpt", path(f("type", "=", ["Views::WorkPackagesTable"])), ADMIN),
    ("views_f_type_eq_team", path(f("type", "=", ["Views::TeamPlanner"])), ADMIN),
    ("views_f_type_eq_calendar", path(f("type", "=", ["Views::WorkPackagesCalendar"])), ADMIN),
    ("views_f_type_eq_bim", path(f("type", "=", ["Views::Bim"])), ADMIN),
    ("views_f_type_plain_gantt", path(f("type", "=", ["Gantt"])), ADMIN),
    ("views_f_type_lower_gantt", path(f("type", "=", ["gantt"])), ADMIN),
    ("views_f_type_not_gantt", path(f("type", "!", ["Views::Gantt"])), ADMIN),
    ("views_f_type_any_blank", path(f("type", "*", [""])), ADMIN),
    ("views_f_type_none_blank", path(f("type", "!*", [""])), ADMIN),
    ("views_f_type_minus1_eq", path(f("type", "=", ["-1"])), ADMIN),
    ("views_f_type_minus1_not", path(f("type", "!", ["-1"])), ADMIN),
    ("views_f_type_star_valid", path(f("type", "*", ["Views::Gantt"])), ADMIN),
    ("views_f_type_none_valid", path(f("type", "!*", ["Views::Gantt"])), ADMIN),
    ("views_f_type_star_multi_valid", path(f("type", "*", ["Views::Gantt", "Views::TeamPlanner"])), ADMIN),
    ("views_f_type_invalid", path(f("type", "=", ["Bogus"])), ADMIN),
    ("views_f_type_blank", path(f("type", "=", [""])), ADMIN),
    ("views_f_type_bad_op", path(f("type", "~", ["Views::Gantt"])), ADMIN),
    ("views_f_type_dup", path(f("type", "=", ["Views::Gantt", "Views::Gantt"])), ADMIN),
    ("views_f_type_multi", path(f("type", "=", ["Views::Gantt", "Views::TeamPlanner"])), ADMIN),
    ("views_f_type_not_multi", path(f("type", "!", ["Views::Gantt", "Views::TeamPlanner"])), ADMIN),
    ("views_f_type_star_bogus", path(f("type", "*", ["Bogus"])), ADMIN),
    ("views_f_combo_project_type_eq", path([{"project": {"operator": "=", "values": ["1"]}}, {"type": {"operator": "=", "values": ["Views::WorkPackagesTable"]}}]), ADMIN),
    ("views_f_combo_project_type_not", path([{"project": {"operator": "=", "values": ["1"]}}, {"type": {"operator": "!", "values": ["Views::Gantt"]}}]), ADMIN),
    ("views_f_unknown_filter", path(f("bogus", "=", ["x"])), ADMIN),
    ("views_f_malformed", "/api/v3/views?filters=notjson", ADMIN),
    ("views_member_project1", path(f("project", "=", ["1"])), MEMBER),
    ("views_member_type_gantt", path(f("type", "=", ["Views::Gantt"])), MEMBER),
    ("views_member_sort_id_asc", path(None, [["id", "asc"]]), MEMBER),
    ("views_sort_id_asc", path(None, [["id", "asc"]]), ADMIN),
    ("views_sort_id_desc", path(None, [["id", "desc"]]), ADMIN),
    ("views_sort_id_bad_direction", path(None, [["id", "up"]]), ADMIN),
    ("views_sort_unknown_name", path(None, [["name", "asc"]]), ADMIN),
    ("views_sort_unknown_bogus", path(None, [["bogus", "asc"]]), ADMIN),
    ("views_sort_malformed", "/api/v3/views?sortBy=abc", ADMIN),
    ("views_sort_id_and_name", path(None, [["id", "asc"], ["name", "asc"]]), ADMIN),
    ("views_sort_name_and_id", path(None, [["name", "asc"], ["id", "asc"]]), ADMIN),
    ("views_sort_empty", path(None, []), ADMIN),
    ("views_sort_id_asc_page2", path(None, [["id", "asc"]], extra="pageSize=2&offset=2"), ADMIN),
]

def call(path, headers):
    req = urllib.request.Request(BASE + path, method="GET")
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=60) as resp:
            status, hdrs, raw = resp.status, resp.headers, resp.read()
    except urllib.error.HTTPError as e:
        status, hdrs, raw = e.code, e.headers, e.read()
    out_headers = {h: hdrs.get(h) for h in KEEP_HEADERS if hdrs.get(h) is not None}
    out_headers["csp_present"] = "yes" if hdrs.get("content-security-policy") else "no"
    text = raw.decode("utf-8", "replace")
    try:
        body_json = json.loads(text)
    except Exception:
        body_json = None
    canon = json.dumps(body_json, sort_keys=True, ensure_ascii=False, separators=(",", ":")) if body_json is not None else text
    return {"method": "GET", "path": path, "role": "anonymous", "extra_headers": headers or {},
            "status": status, "headers": out_headers, "raw_body": text, "body_json": body_json,
            "canonical_body_sha256": hashlib.sha256((canon or text).encode("utf-8")).hexdigest()}

out_dir = sys.argv[1]
os.makedirs(out_dir, exist_ok=True)
manifest = {"base_url": BASE, "tag": "views_filters_orders", "cases": []}
with ThreadPoolExecutor(max_workers=4) as executor:
    results = list(executor.map(lambda item: call(item[1], item[2]), CASES))
for (name, path, headers), rec in zip(CASES, results):
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rec, fh, ensure_ascii=False, indent=2); fh.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
    print(name, rec["status"], len(rec["raw_body"]))
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as fh:
    json.dump(manifest, fh, ensure_ascii=False, indent=2); fh.write("\n")
print("cases:", len(manifest["cases"]))
