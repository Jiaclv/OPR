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

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

LIST = "/api/v3/workspaces"
CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

for name, p, h in [
    ("ws_list_admin_default", LIST, ADMIN),
    ("ws_list_member_default", LIST, MEMBER),
    ("ws_list_outsider_default", LIST, OUTSIDER),
    ("ws_list_anonymous", LIST, {}),
    ("ws_list_expired", LIST, EXPIRED),
    ("ws_list_invalid_token", LIST, INVALID),
    ("ws_list_slash_admin", LIST + "/", ADMIN),
    ("ws_list_slash_anonymous", LIST + "/", {}),
    ("ws_list_filter_active_t", LIST + "?filters=" + enc(f("active", "=", ["t"])), ADMIN),
    ("ws_list_filter_active_f", LIST + "?filters=" + enc(f("active", "=", ["f"])), ADMIN),
    ("ws_list_filter_id1", LIST + "?filters=" + enc(f("id", "=", ["1"])), ADMIN),
    ("ws_list_filter_id999", LIST + "?filters=" + enc(f("id", "=", ["999"])), ADMIN),
    ("ws_list_member_filter_id3", LIST + "?filters=" + enc(f("id", "=", ["3"])), MEMBER),
    ("ws_list_member_filter_id1", LIST + "?filters=" + enc(f("id", "=", ["1"])), MEMBER),
    ("ws_list_filter_name_demo", LIST + "?filters=" + enc(f("name", "~", ["Demo"])), ADMIN),
    ("ws_list_filter_name_equals", LIST + "?filters=" + enc(f("name", "=", ["Scrum project"])), ADMIN),
    ("ws_list_filter_public_t", LIST + "?filters=" + enc(f("public", "=", ["t"])), ADMIN),
    ("ws_list_filter_public_f", LIST + "?filters=" + enc(f("public", "=", ["f"])), ADMIN),
    ("ws_list_filter_templated_t", LIST + "?filters=" + enc(f("templated", "=", ["t"])), ADMIN),
    ("ws_list_sort_name_asc", LIST + "?sortBy=" + enc([["name", "asc"]]), ADMIN),
    ("ws_list_member_sort_name_asc", LIST + "?sortBy=" + enc([["name", "asc"]]), MEMBER),
    ("ws_list_sort_id_desc", LIST + "?sortBy=" + enc([["id", "desc"]]), ADMIN),
    ("ws_list_sort_status_asc", LIST + "?sortBy=" + enc([["projectStatus", "asc"]]), ADMIN),
    ("ws_list_sort_bad_key", LIST + "?sortBy=" + enc([["bogus", "asc"]]), ADMIN),
    ("ws_list_sort_bad_dir", LIST + "?sortBy=" + enc([["name", "up"]]), ADMIN),
    ("ws_list_sort_malformed", LIST + "?sortBy=abc", ADMIN),
    ("ws_list_filter_bogus", LIST + "?filters=" + enc(f("bogus", "=", ["x"])), ADMIN),
    ("ws_list_filter_malformed", LIST + "?filters=abc", ADMIN),
    ("ws_list_page2_size1", LIST + "?pageSize=1&offset=2", ADMIN),
    ("ws_list_page_size0", LIST + "?pageSize=0&offset=1", ADMIN),
    ("ws_list_offset_beyond", LIST + "?pageSize=2&offset=99", ADMIN),
    ("ws_list_csv_admin", LIST + ".csv", ADMIN),
    ("ws_list_xls_admin", LIST + ".xls", ADMIN),
    ("ws_list_pdf_admin", LIST + ".pdf", ADMIN),
    ("ws_list_atom_admin", LIST + ".atom", ADMIN),
    ("ws_list_csv_anonymous", LIST + ".csv", {}),
    ("projects_list_slash_admin", "/api/v3/projects/", ADMIN),
    ("projects_list_slash_anonymous", "/api/v3/projects/", {}),
    ("projects_list_slash_filter_active", "/api/v3/projects/?filters=" + enc(f("active", "=", ["t"])), ADMIN),
    ("ws_detail_1_admin", LIST + "/1", ADMIN),
    ("ws_detail_1_slash_admin", LIST + "/1/", ADMIN),
    ("ws_detail_3_slash_member", LIST + "/3/", MEMBER),
    ("ws_detail_1_slash_member", LIST + "/1/", MEMBER),
    ("ws_detail_999_slash_admin", LIST + "/999/", ADMIN),
    ("ws_detail_abc_slash_admin", LIST + "/abc/", ADMIN),
    ("ws_detail_1_slash_anonymous", LIST + "/1/", {}),
    ("ws_detail_1_slash_expired", LIST + "/1/", EXPIRED),
    ("projects_detail_1_slash_admin", "/api/v3/projects/1/", ADMIN),
    ("projects_detail_3_slash_member", "/api/v3/projects/3/", MEMBER),
    ("projects_detail_1_slash_member", "/api/v3/projects/1/", MEMBER),
    ("projects_detail_999_slash_admin", "/api/v3/projects/999/", ADMIN),
    ("ws_wp_1_slash_admin", LIST + "/1/work_packages/", ADMIN),
    ("projects_wp_1_slash_admin", "/api/v3/projects/1/work_packages/", ADMIN),
    ("ws_wp_3_slash_member", LIST + "/3/work_packages/", MEMBER),
    ("ws_wp_1_slash_member", LIST + "/1/work_packages/", MEMBER),
    ("ws_assignees_1_slash_admin", LIST + "/1/available_assignees/", ADMIN),
    ("projects_assignees_1_slash_admin", "/api/v3/projects/1/available_assignees/", ADMIN),
    ("ws_labels_1_slash_admin", LIST + "/1/labels/", ADMIN),
    ("ws_types_1_slash_admin", LIST + "/1/types/", ADMIN),
    ("ws_categories_1_slash_admin", LIST + "/1/categories/", ADMIN),
    ("ws_versions_1_slash_admin", LIST + "/1/versions/", ADMIN),
    ("projects_types_1_slash_admin", "/api/v3/projects/1/types/", ADMIN),
    ("projects_categories_1_slash_admin", "/api/v3/projects/1/categories/", ADMIN),
    ("projects_versions_1_slash_admin", "/api/v3/projects/1/versions/", ADMIN),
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
manifest = {"base_url": BASE, "tag": "workspaces_collection", "cases": []}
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
