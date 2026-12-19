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

QD = "/api/v3/queries/default"
WQD1 = "/api/v3/workspaces/1/queries/default"
CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

F_STATUS_1 = enc([{"status": {"operator": "=", "values": ["1"]}}])
F_EMPTY = enc([])

for name, p, h in [
    ("qdpdef_admin_default", QD, ADMIN),
    ("qdpdef_member_default", QD, MEMBER),
    ("qdpdef_outsider_default", QD, OUTSIDER),
    ("qdpdef_anonymous", QD, {}),
    ("qdpdef_expired", QD, EXPIRED),
    ("qdpdef_invalid_token", QD, INVALID),
    ("qdpdef_page", QD + "?pageSize=2&offset=2", ADMIN),
    ("qdpdef_filter_status_eq1", QD + "?filters=" + F_STATUS_1, ADMIN),
    ("qdpdef_filter_empty_page", QD + "?filters=" + F_EMPTY + "&pageSize=3", ADMIN),
    ("qdpdef_sort_id_desc", QD + "?sortBy=" + enc([["id", "desc"]]), ADMIN),
    ("qdpdef_columns_id_subject", QD + "?columns%5B%5D=id&columns%5B%5D=subject", ADMIN),
    ("qdpdef_columns_id_due_status", QD + "?columns%5B%5D=id&columns%5B%5D=dueDate&columns%5B%5D=status", ADMIN),
    ("qdpdef_columns_alias_c", QD + "?c%5B%5D=id&c%5B%5D=subject", ADMIN),
    ("qdpdef_columns_json_inline", QD + "?columns=" + enc(["id", "subject"]), ADMIN),
    ("qdpdef_columns_bogus", QD + "?columns%5B%5D=bogus", ADMIN),
    ("qdpdef_highlight_status", QD + "?highlightedAttributes%5B%5D=status", ADMIN),
    ("qdpdef_highlight_due", QD + "?highlightedAttributes%5B%5D=dueDate", ADMIN),
    ("qdpdef_highlight_bogus", QD + "?highlightedAttributes%5B%5D=bogus", ADMIN),
    ("qdpdef_group_status", QD + "?groupBy=status&pageSize=3", ADMIN),
    ("qdpdef_group_status_hier_false", QD + "?groupBy=status&showHierarchies=false&pageSize=3", ADMIN),
    ("qdpdef_group_status_hier_true", QD + "?groupBy=status&showHierarchies=true&pageSize=3", ADMIN),
    ("qdpdef_group_bogus", QD + "?groupBy=bogus", ADMIN),
    ("qdpdef_group_empty", QD + "?groupBy=", ADMIN),
    ("qdpdef_sums_true", QD + "?showSums=true&pageSize=2", ADMIN),
    ("qdpdef_sums_false", QD + "?showSums=false", ADMIN),
    ("qdpdef_timeline_true", QD + "?timelineVisible=true", ADMIN),
    ("qdpdef_timeline_false", QD + "?timelineVisible=false", ADMIN),
    ("qdpdef_zoom_weeks", QD + "?timelineZoomLevel=weeks", ADMIN),
    ("qdpdef_zoom_months", QD + "?timelineZoomLevel=months", ADMIN),
    ("qdpdef_zoom_auto", QD + "?timelineZoomLevel=auto", ADMIN),
    ("qdpdef_highlight_mode_status", QD + "?highlightingMode=status&highlightedAttributes%5B%5D=status", ADMIN),
    ("qdpdef_highlight_mode_inline", QD + "?highlightingMode=inline", ADMIN),
    ("qdpdef_highlight_mode_status_only", QD + "?highlightingMode=status", ADMIN),
    ("qdpdef_valid_subset_true", QD + "?valid_subset=true&pageSize=2", ADMIN),
    ("qdpdef_valid_subset_false", QD + "?valid_subset=false&pageSize=2", ADMIN),
    ("qdpdef_valid_camel_subset", QD + "?validSubset=true&pageSize=2", ADMIN),
    ("qdpdef_combo_global", QD + "?filters=" + F_STATUS_1 + "&sortBy=" + enc([["id", "desc"]]) + "&columns%5B%5D=id&columns%5B%5D=subject&highlightedAttributes%5B%5D=status&groupBy=status&showSums=true&timelineVisible=true&timelineZoomLevel=weeks&highlightingMode=status&pageSize=2&offset=2", ADMIN),
    ("qdpdef_combo_global_inline_hl", QD + "?columns%5B%5D=id&columns%5B%5D=dueDate&highlightedAttributes%5B%5D=dueDate&highlightingMode=inline&includeSubprojects=false&showHierarchies=false&pageSize=5", ADMIN),
    ("qdpdef_workspace1_default", WQD1, ADMIN),
    ("qdpdef_workspace1_columns", WQD1 + "?columns%5B%5D=id&columns%5B%5D=subject", ADMIN),
    ("qdpdef_workspace1_highlight", WQD1 + "?highlightedAttributes%5B%5D=dueDate", ADMIN),
    ("qdpdef_workspace1_group", WQD1 + "?groupBy=status&pageSize=3", ADMIN),
    ("qdpdef_workspace1_group_empty", WQD1 + "?groupBy=", ADMIN),
    ("qdpdef_workspace1_sums", WQD1 + "?showSums=true&pageSize=2", ADMIN),
    ("qdpdef_workspace1_combo", WQD1 + "?columns%5B%5D=id&columns%5B%5D=subject&filters=" + F_STATUS_1 + "&groupBy=status&highlightingMode=status&highlightedAttributes%5B%5D=status&pageSize=2&showSums=true&timelineVisible=true&timelineZoomLevel=weeks", ADMIN),
    ("qdpdef_workspace1_slash_group", WQD1 + "/?groupBy=status&pageSize=2", ADMIN),
    ("qdpdef_workspace1_member_combo", WQD1 + "?columns%5B%5D=id&columns%5B%5D=subject&groupBy=status&pageSize=2", MEMBER),
    ("qdpdef_workspace3_member_columns", "/api/v3/workspaces/3/queries/default?columns%5B%5D=id&columns%5B%5D=status&pageSize=2", MEMBER),
    ("qdpdef_workspace1_member_denied", WQD1 + "?columns%5B%5D=id", MEMBER),
    ("qdpdef_project1_alias_columns", "/api/v3/projects/1/queries/default?columns%5B%5D=id&columns%5B%5D=status&pageSize=2", ADMIN),
    ("qdpdef_workspace99", "/api/v3/workspaces/99/queries/default?columns%5B%5D=id", ADMIN),
    ("qdpdef_workspace1_anonymous", WQD1 + "?columns%5B%5D=id", {}),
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
manifest = {"base_url": BASE, "tag": "query_default_params", "cases": []}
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
