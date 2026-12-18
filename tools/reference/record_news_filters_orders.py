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
    return "/api/v3/news" + ("?" + "&".join(parts) if parts else "")

CASES = [
    ("news_f_project_eq1", path(f("project", "=", ["1"])), ADMIN),
    ("news_f_project_id_camel_eq1", path(f("projectId", "=", ["1"])), ADMIN),
    ("news_f_project_id_snake_eq1", path(f("project_id", "=", ["1"])), ADMIN),
    ("news_f_project_eq2", path(f("project", "=", ["2"])), ADMIN),
    ("news_f_project_not1", path(f("project", "!", ["1"])), ADMIN),
    ("news_f_project_any", path(f("project", "*", [""])), ADMIN),
    ("news_f_project_none", path(f("project", "!*", [""])), ADMIN),
    ("news_f_project_minus1", path(f("project", "=", ["-1"])), ADMIN),
    ("news_f_project_not_minus1", path(f("project", "!", ["-1"])), ADMIN),
    ("news_f_project_invalid_abc", path(f("project", "=", ["abc"])), ADMIN),
    ("news_f_project_blank", path(f("project", "=", [""])), ADMIN),
    ("news_f_project_empty", path(f("project", "=", [])), ADMIN),
    ("news_f_project_bad_op", path(f("project", "~", ["1"])), ADMIN),
    ("news_f_project_dup", path(f("project", "=", ["1", "1"])), ADMIN),
    ("news_f_project_multi", path(f("project", "=", ["1", "2"])), ADMIN),
    ("news_f_project_not_multi", path(f("project", "!", ["1", "2"])), ADMIN),
    ("news_f_project_star_abc", path(f("project", "*", ["abc"])), ADMIN),
    ("news_f_project_member_eq1", path(f("project", "=", ["1"])), MEMBER),
    ("news_f_unknown_filter", path(f("bogus", "=", ["x"])), ADMIN),
    ("news_sort_id_asc", path(None, [["id", "asc"]]), ADMIN),
    ("news_sort_id_desc", path(None, [["id", "desc"]]), ADMIN),
    ("news_sort_created_asc", path(None, [["created_at", "asc"]]), ADMIN),
    ("news_sort_createdAt_desc", path(None, [["createdAt", "desc"]]), ADMIN),
    ("news_sort_updated_asc", path(None, [["updated_at", "asc"]]), ADMIN),
    ("news_sort_updatedAt_desc", path(None, [["updatedAt", "desc"]]), ADMIN),
    ("news_sort_id_bad_direction", path(None, [["id", "up"]]), ADMIN),
    ("news_sort_created_bad_direction", path(None, [["created_at", "up"]]), ADMIN),
    ("news_sort_updated_bad_direction", path(None, [["updated_at", "up"]]), ADMIN),
    ("news_sort_unknown_bogus", path(None, [["bogus", "asc"]]), ADMIN),
    ("news_sort_unknown_name", path(None, [["name", "asc"]]), ADMIN),
    ("news_sort_unknown_created_on", path(None, [["created_on", "asc"]]), ADMIN),
    ("news_sort_unknown_updated_on", path(None, [["updated_on", "asc"]]), ADMIN),
    ("news_sort_unknown_cf1", path(None, [["cf_1", "asc"]]), ADMIN),
    ("news_sort_unknown_customField1", path(None, [["customField1", "asc"]]), ADMIN),
    ("news_sort_malformed", "/api/v3/news?sortBy=abc", ADMIN),
    ("news_sort_empty", path(None, []), ADMIN),
    ("news_sort_multi_created_id", path(None, [["created_at", "asc"], ["id", "asc"]]), ADMIN),
    ("news_sort_multi_id_desc_created_asc", path(None, [["id", "desc"], ["created_at", "asc"]]), ADMIN),
    ("news_sort_with_filter", path(f("project", "=", ["1"]), [["id", "desc"]]), ADMIN),
    ("news_sort_id_asc_page2", path(None, [["id", "asc"]], extra="pageSize=2&offset=2"), ADMIN),
    ("news_filters_malformed", "/api/v3/news?filters=notjson", ADMIN),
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
manifest = {"base_url": BASE, "tag": "news_filters_orders", "cases": []}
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
