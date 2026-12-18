import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}

def enc(filters):
    raw = json.dumps(filters, separators=(",", ":"))
    return urllib.parse.quote(raw, safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters=None, sort=None, extra=None):
    parts = []
    if filters is not None:
        parts.append("filters=" + enc(filters))
    if sort is not None:
        parts.append("sortBy=" + urllib.parse.quote(json.dumps(sort, separators=(",", ":")), safe=""))
    if extra:
        parts.append(extra)
    return "/api/v3/queries" + (("?" + "&".join(parts)) if parts else "")

CASES = [
    ("queries_f_project_eq_1_admin", path(f("project", "=", ["1"])), ADMIN),
    ("queries_f_project_eq_2_admin", path(f("project", "=", ["2"])), ADMIN),
    ("queries_f_project_eq_1_2_admin", path(f("project", "=", ["1", "2"])), ADMIN),
    ("queries_f_project_not_1_admin", path(f("project", "!", ["1"])), ADMIN),
    ("queries_f_project_any_admin", path(f("project", "*", [""])), ADMIN),
    ("queries_f_project_none_admin", path(f("project", "!*", [""])), ADMIN),
    ("queries_f_project_eq_999_admin", path(f("project", "=", ["999"])), ADMIN),
    ("queries_f_project_invalid_abc_admin", path(f("project", "=", ["abc"])), ADMIN),
    ("queries_f_project_blank_admin", path(f("project", "=", [""])), ADMIN),
    ("queries_f_project_bad_op_tilde_admin", path(f("project", "~", ["1"])), ADMIN),
    ("queries_f_project_snake_id_eq_1_admin", path(f("project_id", "=", ["1"])), ADMIN),
    ("queries_f_project_id_not_1_admin", path(f("project_id", "!", ["1"])), ADMIN),
    ("queries_f_proj_ident_eq_demo_admin", path(f("projectIdentifier", "=", ["demo-project"])), ADMIN),
    ("queries_f_proj_ident_eq_scrum_admin", path(f("projectIdentifier", "=", ["your-scrum-project"])), ADMIN),
    ("queries_f_proj_ident_not_demo_admin", path(f("projectIdentifier", "!", ["demo-project"])), ADMIN),
    ("queries_f_proj_ident_eq_ref_p1_admin", path(f("projectIdentifier", "=", ["ref-p1"])), ADMIN),
    ("queries_f_proj_ident_eq_multi_admin", path(f("projectIdentifier", "=", ["demo-project", "your-scrum-project"])), ADMIN),
    ("queries_f_proj_ident_not_multi_admin", path(f("projectIdentifier", "!", ["demo-project", "your-scrum-project"])), ADMIN),
    ("queries_f_proj_ident_invalid_admin", path(f("projectIdentifier", "=", ["Demo"])), ADMIN),
    ("queries_f_proj_ident_any_invalid_admin", path(f("projectIdentifier", "*", [""])), ADMIN),
    ("queries_f_proj_ident_none_invalid_admin", path(f("projectIdentifier", "!*", [""])), ADMIN),
    ("queries_f_proj_ident_blank_admin", path(f("projectIdentifier", "=", [""])), ADMIN),
    ("queries_f_proj_ident_dup_admin", path(f("projectIdentifier", "=", ["demo-project", "demo-project"])), ADMIN),
    ("queries_f_proj_ident_tilde_admin", path(f("projectIdentifier", "~", ["demo"])), ADMIN),
    ("queries_f_updated_at_eq_d_16_admin", path(f("updatedAt", "=d", ["2026-12-16"])), ADMIN),
    ("queries_f_updated_at_gt_d_16_admin", path(f("updatedAt", ">d", ["2026-12-16"])), ADMIN),
    ("queries_f_updated_at_lt_d_17_admin", path(f("updatedAt", "<d", ["2026-12-17"])), ADMIN),
    ("queries_f_updated_at_eq_d_17_admin", path(f("updatedAt", "=d", ["2026-12-17"])), ADMIN),
    ("queries_f_updated_at_between_15_17_admin", path(f("updatedAt", "<>d", ["2026-12-15", "2026-12-17"])), ADMIN),
    ("queries_f_updated_at_bad_date_admin", path(f("updatedAt", "=d", ["bad"])), ADMIN),
    ("queries_f_updated_at_blank_admin", path(f("updatedAt", "=d", [""])), ADMIN),
    ("queries_f_updated_at_bad_op_eq_admin", path(f("updatedAt", "=", ["2026-12-16"])), ADMIN),
    ("queries_f_id_eq_1_admin", path(f("id", "=", ["1"])), ADMIN),
    ("queries_f_id_eq_1_2_admin", path(f("id", "=", ["1", "2"])), ADMIN),
    ("queries_f_id_not_1_admin", path(f("id", "!", ["1"])), ADMIN),
    ("queries_f_id_ge_30_admin", path(f("id", ">=", ["30"])), ADMIN),
    ("queries_f_id_le_2_admin", path(f("id", "<=", ["2"])), ADMIN),
    ("queries_f_id_any_admin", path(f("id", "*", [""])), ADMIN),
    ("queries_f_id_none_admin", path(f("id", "!*", [""])), ADMIN),
    ("queries_f_id_invalid_abc_admin", path(f("id", "=", ["abc"])), ADMIN),
    ("queries_f_id_blank_admin", path(f("id", "=", [""])), ADMIN),
    ("queries_f_id_bad_op_tilde_admin", path(f("id", "~", ["1"])), ADMIN),
    ("queries_f_combo_project_id_admin", path([{"project": {"operator": "=", "values": ["1"]}}, {"id": {"operator": ">=", "values": ["1"]}}]), ADMIN),
    ("queries_f_combo_project_ident_conflict_admin", path([{"project": {"operator": "=", "values": ["1"]}}, {"projectIdentifier": {"operator": "=", "values": ["your-scrum-project"]}}]), ADMIN),
    ("queries_s_sort_id_asc_admin", path(sort=[["id", "asc"]]), ADMIN),
    ("queries_s_sort_name_asc_admin", path(sort=[["name", "asc"]]), ADMIN),
    ("queries_s_sort_bogus_asc_admin", path(sort=[["bogus", "asc"]]), ADMIN),
    ("queries_p_page_size_5_admin", path(extra="pageSize=5"), ADMIN),
    ("queries_p_page_size_5_offset_2_admin", path(extra="pageSize=5&offset=2"), ADMIN),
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
manifest = {"base_url": BASE, "tag": "queries_list_filters", "cases": []}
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
