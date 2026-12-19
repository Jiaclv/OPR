import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
OUTSIDER = {"Authorization": "Bearer " + TOKENS["ref_auth_outsider"]}
EXPIRED = {"Authorization": "Bearer " + TOKENS["ref_auth_expired"]}
INVALID = {"Authorization": "Bearer opapi-invalid"}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

def q(value):
    return urllib.parse.quote(value, safe="")

def f(*items):
    return [items]

BASE_PATH = "/api/v3/queries/3"
CASES = []
def add(name, path=BASE_PATH, headers=ADMIN):
    CASES.append((name, path, headers))

for name, p, h in [
    ("qdp_base_q3", BASE_PATH, ADMIN),
    ("qdp_page_size2_offset2", BASE_PATH + "?pageSize=2&offset=2", ADMIN),
    ("qdp_offset2_page_size2", BASE_PATH + "?offset=2&pageSize=2", ADMIN),
    ("qdp_page_size0", BASE_PATH + "?pageSize=0", ADMIN),
    ("qdp_page_size_abc", BASE_PATH + "?pageSize=abc", ADMIN),
    ("qdp_offset_abc", BASE_PATH + "?offset=abc", ADMIN),
    ("qdp_offset0", BASE_PATH + "?offset=0", ADMIN),
    ("qdp_offset99_size2", BASE_PATH + "?offset=99&pageSize=2", ADMIN),
    ("qdp_offset5_size2", BASE_PATH + "?pageSize=2&offset=5", ADMIN),
    ("qdp_filter_status_eq1", BASE_PATH + "?filters=" + enc([{"status": {"operator": "=", "values": ["1"]}}]), ADMIN),
    ("qdp_filter_status_eq1_page", BASE_PATH + "?filters=" + enc([{"status": {"operator": "=", "values": ["1"]}}]) + "&pageSize=2&offset=2", ADMIN),
    ("qdp_filter_status_open_page", BASE_PATH + "?filters=" + enc([{"status": {"operator": "o", "values": []}}]) + "&pageSize=2&offset=2", ADMIN),
    ("qdp_filter_empty_page", BASE_PATH + "?filters=" + enc([]) + "&pageSize=2&offset=2", ADMIN),
    ("qdp_filter_status_alias_snake", BASE_PATH + "?filters=" + enc([{"status_id": {"operator": "=", "values": ["1"]}}]), ADMIN),
    ("qdp_filter_type_eq1", BASE_PATH + "?filters=" + enc([{"type": {"operator": "=", "values": ["1"]}}]), ADMIN),
    ("qdp_filter_assignee_eq4", BASE_PATH + "?filters=" + enc([{"assignee": {"operator": "=", "values": ["4"]}}]), ADMIN),
    ("qdp_filter_malformed", BASE_PATH + "?filters=abc", ADMIN),
    ("qdp_filter_bogus", BASE_PATH + "?filters=" + enc([{"bogus": {"operator": "=", "values": ["x"]}}]), ADMIN),
    ("qdp_sort_id_desc", BASE_PATH + "?sortBy=" + enc([["id", "desc"]]), ADMIN),
    ("qdp_sort_status_asc", BASE_PATH + "?sortBy=" + enc([["status", "asc"]]), ADMIN),
    ("qdp_sort_malformed", BASE_PATH + "?sortBy=abc", ADMIN),
    ("qdp_sort_bogus", BASE_PATH + "?sortBy=" + enc([["bogus", "asc"]]), ADMIN),
    ("qdp_columns_id_subject", BASE_PATH + "?columns%5B%5D=id&columns%5B%5D=subject", ADMIN),
    ("qdp_columns_id_subject_status_due", BASE_PATH + "?columns%5B%5D=id&columns%5B%5D=subject&columns%5B%5D=status&columns%5B%5D=dueDate", ADMIN),
    ("qdp_columns_json_inline", BASE_PATH + "?columns=" + enc(["id", "subject"]), ADMIN),
    ("qdp_columns_bogus", BASE_PATH + "?columns%5B%5D=bogus", ADMIN),
    ("qdp_highlight_status", BASE_PATH + "?highlightedAttributes%5B%5D=status", ADMIN),
    ("qdp_highlight_due", BASE_PATH + "?highlightedAttributes%5B%5D=dueDate", ADMIN),
    ("qdp_highlight_bogus", BASE_PATH + "?highlightedAttributes%5B%5D=bogus", ADMIN),
    ("qdp_sums_true_page2", BASE_PATH + "?showSums=true&pageSize=2", ADMIN),
    ("qdp_sums_false", BASE_PATH + "?showSums=false", ADMIN),
    ("qdp_sums_true_empty_filter", BASE_PATH + "?showSums=true&filters=" + enc([]) + "&pageSize=3", ADMIN),
    ("qdp_hierarchies_false", BASE_PATH + "?showHierarchies=false", ADMIN),
    ("qdp_hierarchies_true", BASE_PATH + "?showHierarchies=true", ADMIN),
    ("qdp_include_subprojects_false", BASE_PATH + "?includeSubprojects=false", ADMIN),
    ("qdp_timeline_false", BASE_PATH + "?timelineVisible=false", ADMIN),
    ("qdp_zoom_weeks", BASE_PATH + "?timelineZoomLevel=weeks", ADMIN),
    ("qdp_zoom_auto", BASE_PATH + "?timelineZoomLevel=auto", ADMIN),
    ("qdp_highlight_mode_status", BASE_PATH + "?highlightingMode=status", ADMIN),
    ("qdp_valid_subset_true", BASE_PATH + "?valid_subset=true&pageSize=2", ADMIN),
    ("qdp_valid_subset_true_false", BASE_PATH + "?valid_subset=false&pageSize=2", ADMIN),
    ("qdp_valid_camel_subset", BASE_PATH + "?validSubset=true&pageSize=2", ADMIN),
    ("qdp_combo_all", BASE_PATH + "?filters=" + enc([{"status": {"operator": "=", "values": ["1"]}}]) + "&sortBy=" + enc([["id", "desc"]]) + "&columns%5B%5D=id&columns%5B%5D=subject&columns%5B%5D=status&columns%5B%5D=dueDate&highlightedAttributes%5B%5D=status&showSums=true&showHierarchies=false&includeSubprojects=false&timelineVisible=false&timelineZoomLevel=weeks&highlightingMode=status&pageSize=2&offset=2", ADMIN),
    ("qdp_member_q3", BASE_PATH + "?pageSize=2", MEMBER),
    ("qdp_outsider_q3", BASE_PATH + "?pageSize=2", OUTSIDER),
    ("qdp_anonymous_q3", BASE_PATH + "?pageSize=2", {}),
    ("qdp_expired_q3", BASE_PATH + "?pageSize=2", EXPIRED),
    ("qdp_invalid_token_q3", BASE_PATH + "?pageSize=2", INVALID),
    ("qdp_missing_999", "/api/v3/queries/999?pageSize=2", ADMIN),
    ("qdp_abc", "/api/v3/queries/abc?pageSize=2", ADMIN),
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
manifest = {"base_url": BASE, "tag": "query_detail_params", "cases": []}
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
