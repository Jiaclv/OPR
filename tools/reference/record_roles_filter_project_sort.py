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

def rpath(filters):
    return "/api/v3/roles?pageSize=50&filters=" + enc(filters)

def ppath(filters, sort=None):
    q = "pageSize=20&filters=" + enc(filters)
    if sort is not None:
        q += "&sortBy=" + urllib.parse.quote(json.dumps(sort, separators=(",", ":")), safe="")
    return "/api/v3/projects?" + q

CASES = [
    ("roles_f_aba_key_camel_admin", rpath(f("allowsBecomingAssignee", "=", ["t"])), ADMIN),
    ("roles_f_aba_key_snake_admin", rpath(f("allows_becoming_assignee", "=", ["t"])), ADMIN),
    ("roles_f_aba_eq_t_admin", rpath(f("allowsBecomingAssignee", "=", ["t"])), ADMIN),
    ("roles_f_aba_eq_f_admin", rpath(f("allowsBecomingAssignee", "=", ["f"])), ADMIN),
    ("roles_f_aba_not_t_admin", rpath(f("allowsBecomingAssignee", "!", ["t"])), ADMIN),
    ("roles_f_aba_not_f_admin", rpath(f("allowsBecomingAssignee", "!", ["f"])), ADMIN),
    ("roles_f_aba_invalid_value_admin", rpath(f("allowsBecomingAssignee", "=", ["yes"])), ADMIN),
    ("roles_f_aba_blank_eq_admin", rpath(f("allowsBecomingAssignee", "=", [""])), ADMIN),
    ("roles_f_aba_blank_not_admin", rpath(f("allowsBecomingAssignee", "!", [""])), ADMIN),
    ("roles_f_aba_bad_op_any_admin", rpath(f("allowsBecomingAssignee", "*", [""])), ADMIN),
    ("roles_f_aba_bad_op_tilde_admin", rpath(f("allowsBecomingAssignee", "~", ["t"])), ADMIN),
    ("roles_f_aba_multi_admin", rpath(f("allowsBecomingAssignee", "=", ["t", "f"])), ADMIN),
    ("roles_f_aba_dup_admin", rpath(f("allowsBecomingAssignee", "=", ["t", "t"])), ADMIN),
    ("proj_s_status_asc_admin", ppath([], [["projectStatus", "asc"]]), ADMIN),
    ("proj_s_status_desc_admin", ppath([], [["projectStatus", "desc"]]), ADMIN),
    ("proj_s_status_asc_filter_public_admin", ppath(f("public", "=", ["f"]), [["projectStatus", "asc"]]), ADMIN),
    ("proj_s_name_asc_status_desc_admin", ppath([], [["name", "asc"], ["projectStatus", "desc"]]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "roles_filter_project_sort", "cases": []}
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
