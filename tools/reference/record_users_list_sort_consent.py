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

def path(filters, sort=None):
    q = "pageSize=20&filters=" + enc(filters)
    if sort is not None:
        q += "&sortBy=" + urllib.parse.quote(json.dumps(sort, separators=(",", ":")), safe="")
    return "/api/v3/users?" + q

CASES = [
    ("users_s_name_asc_admin", path([], [["name", "asc"]]), ADMIN),
    ("users_s_name_desc_admin", path([], [["name", "desc"]]), ADMIN),
    ("users_s_name_desc_filter_ref_admin", path(f("name", "~", ["Ref"]), [["name", "desc"]]), ADMIN),
    ("users_s_name_asc_id_asc_admin", path([], [["name", "asc"], ["id", "asc"]]), ADMIN),
    ("users_s_name_asc_id_desc_admin", path([], [["name", "asc"], ["id", "desc"]]), ADMIN),
    ("users_s_name_asc_login_desc_admin", path([], [["name", "asc"], ["login", "desc"]]), ADMIN),
    ("users_s_name_bad_dir_admin", path([], [["name", "zz"]]), ADMIN),
    ("users_f_consent_gt_admin", path(f("consentedAt", ">d", ["2026-12-01"])), ADMIN),
    ("users_f_consent_lt_admin", path(f("consentedAt", "<d", ["2026-12-01"])), ADMIN),
    ("users_f_consent_eq_admin", path(f("consentedAt", "=d", ["2026-12-16"])), ADMIN),
    ("users_f_consent_between_admin", path(f("consentedAt", "<>d", ["2026-12-01", "2026-12-31"])), ADMIN),
    ("users_f_consent_between_open_admin", path(f("consentedAt", "<>d", ["", "2026-12-31"])), ADMIN),
    ("users_f_consent_key_snake_admin", path(f("consented_at", ">d", ["2026-12-01"])), ADMIN),
    ("users_f_consent_invalid_value_admin", path(f("consentedAt", "=d", ["notadate"])), ADMIN),
    ("users_f_consent_blank_admin", path(f("consentedAt", "=d", [""])), ADMIN),
    ("users_f_consent_bad_op_eq_admin", path(f("consentedAt", "=", ["2026-12-01"])), ADMIN),
    ("users_f_consent_bad_op_star_admin", path(f("consentedAt", "*", [""])), ADMIN),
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
manifest = {"base_url": BASE, "tag": "users_list_sort_consent", "cases": []}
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
