import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
OUTSIDER = {"Authorization": "Bearer " + TOKENS["ref_auth_outsider"]}
INVALID = {"Authorization": "Bearer opapi-invalid"}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

def q(bits):
    return ("?" + "&".join(bits)) if bits else ""

CASES = [
    ("ext_projects_csv_admin", "/api/v3/projects.csv", ADMIN),
    ("ext_projects_xls_admin", "/api/v3/projects.xls", ADMIN),
    ("ext_projects_pdf_admin", "/api/v3/projects.pdf", ADMIN),
    ("ext_projects_atom_admin", "/api/v3/projects.atom", ADMIN),
    ("ext_projects_csv_filter_sort_page2", "/api/v3/projects.csv" + q(["filters=%5B%5D", "sortBy=" + enc([["id", "asc"]]), "pageSize=2", "offset=2"]), ADMIN),
    ("ext_projects_xls_unknown_filter", "/api/v3/projects.xls" + q(["filters=" + enc([{"bogus": {"operator": "=", "values": ["x"]}}])]), ADMIN),
    ("ext_projects_csv_malformed_sort", "/api/v3/projects.csv?sortBy=abc", ADMIN),
    ("ext_projects_csv_member", "/api/v3/projects.csv", MEMBER),
    ("ext_projects_csv_anonymous", "/api/v3/projects.csv", None),
    ("ext_projects_xls_invalid_token", "/api/v3/projects.xls", INVALID),
    ("ext_wp_csv_admin", "/api/v3/work_packages.csv?pageSize=2", ADMIN),
    ("ext_wp_xls_admin", "/api/v3/work_packages.xls?pageSize=2", ADMIN),
    ("ext_wp_pdf_admin", "/api/v3/work_packages.pdf?pageSize=1", ADMIN),
    ("ext_wp_atom_admin", "/api/v3/work_packages.atom?pageSize=1", ADMIN),
    ("ext_wp_csv_filter_sort", "/api/v3/work_packages.csv" + q(["filters=" + enc([{"status": {"operator": "o", "values": [""]}}]), "sortBy=" + enc([["id", "desc"]]), "pageSize=1"]), ADMIN),
    ("ext_wp_csv_malformed_filters", "/api/v3/work_packages.csv?filters=notjson", ADMIN),
    ("ext_wp_xls_unknown_sort", "/api/v3/work_packages.xls" + q(["sortBy=" + enc([["bogus", "asc"]])]), ADMIN),
    ("ext_wp_csv_member", "/api/v3/work_packages.csv?pageSize=1", MEMBER),
    ("ext_wp_csv_anonymous", "/api/v3/work_packages.csv?pageSize=1", None),
    ("ext_workspace_csv_refp1", "/api/v3/workspaces/ref-p1/work_packages.csv?pageSize=1", ADMIN),
    ("ext_workspace_xls_refp1", "/api/v3/workspaces/ref-p1/work_packages.xls?pageSize=1", ADMIN),
    ("ext_workspace_pdf_numeric3", "/api/v3/workspaces/3/work_packages.pdf?pageSize=1", ADMIN),
    ("ext_workspace_atom_refp1", "/api/v3/workspaces/ref-p1/work_packages.atom?pageSize=1", ADMIN),
    ("ext_workspace_csv_show_sums", "/api/v3/workspaces/ref-p1/work_packages.csv?pageSize=1&showSums=true", ADMIN),
    ("ext_workspace_csv_member", "/api/v3/workspaces/ref-p1/work_packages.csv?pageSize=1", MEMBER),
    ("ext_workspace_csv_outsider", "/api/v3/workspaces/ref-p1/work_packages.csv?pageSize=1", OUTSIDER),
    ("ext_workspace_csv_anonymous", "/api/v3/workspaces/ref-p1/work_packages.csv?pageSize=1", None),
    ("ext_workspace_xls_missing", "/api/v3/workspaces/nope/work_packages.xls?pageSize=1", ADMIN),
    ("ext_project_wp_refp1", "/api/v3/projects/ref-p1/work_packages?pageSize=1", ADMIN),
    ("ext_project_wp_numeric3", "/api/v3/projects/3/work_packages?pageSize=1", ADMIN),
    ("ext_project_wp_csv_refp1", "/api/v3/projects/ref-p1/work_packages.csv?pageSize=1", ADMIN),
    ("ext_project_wp_xls_refp1", "/api/v3/projects/ref-p1/work_packages.xls?pageSize=1", ADMIN),
    ("ext_project_wp_pdf_numeric3", "/api/v3/projects/3/work_packages.pdf?pageSize=1", ADMIN),
    ("ext_project_wp_atom_refp1", "/api/v3/projects/ref-p1/work_packages.atom?pageSize=1", ADMIN),
    ("ext_project_wp_csv_filter_sort", "/api/v3/projects/ref-p1/work_packages.csv" + q(["filters=" + enc([{"status": {"operator": "o", "values": [""]}}]), "sortBy=" + enc([["id", "desc"]]), "pageSize=1"]), ADMIN),
    ("ext_project_wp_csv_member", "/api/v3/projects/ref-p1/work_packages.csv?pageSize=1", MEMBER),
    ("ext_project_wp_csv_outsider", "/api/v3/projects/ref-p1/work_packages.csv?pageSize=1", OUTSIDER),
    ("ext_project_wp_csv_anonymous", "/api/v3/projects/ref-p1/work_packages.csv?pageSize=1", None),
    ("ext_project_wp_xls_missing", "/api/v3/projects/nope/work_packages.xls?pageSize=1", ADMIN),
    ("ext_project_wp_xls_unknown_sort", "/api/v3/projects/ref-p1/work_packages.xls" + q(["sortBy=" + enc([["bogus", "asc"]])]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "collection_export_extensions", "cases": []}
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
