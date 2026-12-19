import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
EXPIRED = {"Authorization": "Bearer " + TOKENS["ref_auth_expired"]}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

BASE_PATH = "/api/v3/queries/3"
CASES = []
def add(name, path, headers=ADMIN):
    CASES.append((name, path, headers))

for name, p, h in [
    ("qdg_status_page3", BASE_PATH + "?groupBy=status&pageSize=3", ADMIN),
    ("qdg_status_page3_offset2", BASE_PATH + "?groupBy=status&pageSize=3&offset=2", ADMIN),
    ("qdg_status_page0", BASE_PATH + "?groupBy=status&pageSize=0", ADMIN),
    ("qdg_status_filter_empty", BASE_PATH + "?groupBy=status&filters=" + enc([]) + "&pageSize=3", ADMIN),
    ("qdg_priority_page3", BASE_PATH + "?groupBy=priority&pageSize=3", ADMIN),
    ("qdg_type_page3", BASE_PATH + "?groupBy=type&pageSize=3", ADMIN),
    ("qdg_project_page3", BASE_PATH + "?groupBy=project&pageSize=3", ADMIN),
    ("qdg_assignee_page3", BASE_PATH + "?groupBy=assigned_to&pageSize=3", ADMIN),
    ("qdg_assignee_alias_page3", BASE_PATH + "?groupBy=assignee&pageSize=3", ADMIN),
    ("qdg_done_ratio_page3", BASE_PATH + "?groupBy=done_ratio&pageSize=3", ADMIN),
    ("qdg_status_sums_page3", BASE_PATH + "?groupBy=status&showSums=true&pageSize=3", ADMIN),
    ("qdg_priority_sums_page2", BASE_PATH + "?groupBy=priority&showSums=true&pageSize=2", ADMIN),
    ("qdg_status_hier_false", BASE_PATH + "?groupBy=status&showHierarchies=false&pageSize=3", ADMIN),
    ("qdg_status_hier_true_error", BASE_PATH + "?groupBy=status&showHierarchies=true", ADMIN),
    ("qdg_bogus", BASE_PATH + "?groupBy=bogus", ADMIN),
    ("qdg_blank", BASE_PATH + "?groupBy=", ADMIN),
    ("qdg_blank_page2", BASE_PATH + "?groupBy=&pageSize=2", ADMIN),
    ("qdg_status_sort_desc", BASE_PATH + "?groupBy=status&sortBy=" + enc([["id", "desc"]]) + "&pageSize=3", ADMIN),
    ("qdg_status_columns", BASE_PATH + "?groupBy=status&columns%5B%5D=id&columns%5B%5D=subject&pageSize=2", ADMIN),
    ("qdg_status_highlight_mode", BASE_PATH + "?groupBy=status&highlightingMode=status&highlightedAttributes%5B%5D=status&pageSize=2", ADMIN),
    ("qdg_status_valid_subset", BASE_PATH + "?groupBy=status&valid_subset=true&pageSize=2", ADMIN),
    ("qdg_status_summary_page2", BASE_PATH + "?groupBy=status&showSums=false&pageSize=2", ADMIN),
    ("qdg_parent_group_bogus", BASE_PATH + "?groupBy=parent", ADMIN),
    ("qdg_member", BASE_PATH + "?groupBy=status&pageSize=2", MEMBER),
    ("qdg_expired", BASE_PATH + "?groupBy=status&pageSize=2", EXPIRED),
    ("qdg_anonymous", BASE_PATH + "?groupBy=status&pageSize=2", {}),
    ("qdg_missing_query", "/api/v3/queries/999?groupBy=status", ADMIN),
    ("qdg_status_with_type_filter", BASE_PATH + "?groupBy=status&filters=" + enc([{"type": {"operator": "=", "values": ["1"]}}]) + "&pageSize=2", ADMIN),
    ("qdg_type_with_status_filter", BASE_PATH + "?groupBy=type&filters=" + enc([{"status": {"operator": "=", "values": ["1"]}}]) + "&pageSize=2", ADMIN),
    ("qdg_status_combo_all", BASE_PATH + "?columns%5B%5D=id&columns%5B%5D=subject&filters=" + enc([{"status": {"operator": "=", "values": ["1"]}}]) + "&groupBy=status&highlightedAttributes%5B%5D=status&highlightingMode=status&pageSize=2&showHierarchies=false&showSums=true&timelineVisible=false&timelineZoomLevel=weeks", ADMIN),
]:
    add(name, p, h)

names = [c[0] for c in CASES]
assert len(names) == len(set(names)), "duplicate case name"
assert len(names) == len({n.lower() for n in names}), "duplicate case-insensitive name"

def call(path, headers):
    req = urllib.request.Request(BASE + path, method="GET")
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=120) as resp:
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
manifest = {"base_url": BASE, "tag": "query_detail_group_by", "cases": []}
with ThreadPoolExecutor(max_workers=4) as executor:
    results = list(executor.map(lambda item: call(item[1], item[2]), CASES))
for (name, path_value, headers), rec in zip(CASES, results):
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rec, fh, ensure_ascii=False, indent=2); fh.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as fh:
    json.dump(manifest, fh, ensure_ascii=False, indent=2); fh.write("\n")
print("cases:", len(manifest["cases"]))
