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

def path(filters=None, sort=None, extra="pageSize=20"):
    parts = [extra]
    if filters is not None:
        parts.append("filters=" + enc(filters))
    if sort is not None:
        parts.append("sortBy=" + enc(sort))
    return "/api/v3/recurring_meetings?" + "&".join(parts)

CASES = [
    ("recurring_f_project_eq1", path(f("project", "=", ["1"])), ADMIN),
    ("recurring_f_project_eq3", path(f("project", "=", ["3"])), ADMIN),
    ("recurring_f_project_not1", path(f("project", "!", ["1"])), ADMIN),
    ("recurring_f_project_any", path(f("project", "*", [""])), ADMIN),
    ("recurring_f_project_none", path(f("project", "!*", [""])), ADMIN),
    ("recurring_f_project_minus1", path(f("project", "=", ["-1"])), ADMIN),
    ("recurring_f_project_invalid", path(f("project", "=", ["abc"])), ADMIN),
    ("recurring_f_project_blank", path(f("project", "=", [""])), ADMIN),
    ("recurring_f_project_empty", path(f("project", "=", [])), ADMIN),
    ("recurring_f_project_bad_op", path(f("project", "~", ["1"])), ADMIN),
    ("recurring_f_project_dup", path(f("project", "=", ["1", "1"])), ADMIN),
    ("recurring_f_projectId_eq1", path(f("projectId", "=", ["1"])), ADMIN),
    ("recurring_f_project_id_eq1", path(f("project_id", "=", ["1"])), ADMIN),
    ("recurring_f_author_eq4", path(f("author", "=", ["4"])), ADMIN),
    ("recurring_f_authorId_eq4", path(f("authorId", "=", ["4"])), ADMIN),
    ("recurring_f_author_id_eq4", path(f("author_id", "=", ["4"])), ADMIN),
    ("recurring_f_authorId_eq5", path(f("authorId", "=", ["5"])), ADMIN),
    ("recurring_f_authorId_multiple", path(f("authorId", "=", ["4", "5"])), ADMIN),
    ("recurring_f_authorId_minus1", path(f("authorId", "=", ["-1"])), ADMIN),
    ("recurring_f_authorId_me", path(f("authorId", "=", ["me"])), ADMIN),
    ("recurring_f_authorId_not4", path(f("authorId", "!", ["4"])), ADMIN),
    ("recurring_f_authorId_star", path(f("authorId", "*", ["4"])), ADMIN),
    ("recurring_f_authorId_none", path(f("authorId", "!*", [""])), ADMIN),
    ("recurring_f_authorId_invalid", path(f("authorId", "=", ["abc"])), ADMIN),
    ("recurring_f_authorId_blank", path(f("authorId", "=", [""])), ADMIN),
    ("recurring_f_authorId_empty", path(f("authorId", "=", [])), ADMIN),
    ("recurring_f_authorId_bad_op_blank", path(f("authorId", "!", [""])), ADMIN),
    ("recurring_f_combo_project_author", path([{"project": {"operator": "=", "values": ["1"]}}, {"authorId": {"operator": "=", "values": ["4"]}}]), ADMIN),
    ("recurring_f_combo_project2_author4", path([{"project": {"operator": "=", "values": ["3"]}}, {"authorId": {"operator": "=", "values": ["4"]}}]), ADMIN),
    ("recurring_f_unknown_filter", path(f("bogus", "=", ["x"])), ADMIN),
    ("recurring_f_malformed", "/api/v3/recurring_meetings?filters=notjson", ADMIN),
    ("recurring_f_member_project1", path(f("project", "=", ["1"])), MEMBER),
    ("recurring_f_member_author4", path(f("authorId", "=", ["4"])), MEMBER),
    ("recurring_sort_id_asc", path(None, [["id", "asc"]]), ADMIN),
    ("recurring_sort_id_desc", path(None, [["id", "desc"]]), ADMIN),
    ("recurring_sort_start_time_asc", path(None, [["start_time", "asc"]]), ADMIN),
    ("recurring_sort_startTime_desc", path(None, [["startTime", "desc"]]), ADMIN),
    ("recurring_sort_created_at_asc", path(None, [["created_at", "asc"]]), ADMIN),
    ("recurring_sort_createdAt_desc", path(None, [["createdAt", "desc"]]), ADMIN),
    ("recurring_sort_bad_dir_id", path(None, [["id", "up"]]), ADMIN),
    ("recurring_sort_bad_dir_start", path(None, [["start_time", "up"]]), ADMIN),
    ("recurring_sort_bad_dir_created", path(None, [["created_at", "up"]]), ADMIN),
    ("recurring_sort_unknown_bogus", path(None, [["bogus", "asc"]]), ADMIN),
    ("recurring_sort_unknown_name", path(None, [["name", "asc"]]), ADMIN),
    ("recurring_sort_unknown_created_on", path(None, [["created_on", "asc"]]), ADMIN),
    ("recurring_sort_unknown_cf1", path(None, [["cf_1", "asc"]]), ADMIN),
    ("recurring_sort_malformed", "/api/v3/recurring_meetings?sortBy=abc", ADMIN),
    ("recurring_sort_empty", path(None, []), ADMIN),
    ("recurring_sort_multi", path(None, [["start_time", "asc"], ["id", "asc"]]), ADMIN),
    ("recurring_sort_with_filter", path(f("project", "=", ["1"]), [["id", "desc"]]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "recurring_meetings_filters", "cases": []}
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
