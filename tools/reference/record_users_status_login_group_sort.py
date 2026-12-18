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

def path(filters=None, sort=None, extra="pageSize=50"):
    parts = [extra]
    if filters is not None:
        parts.append("filters=" + enc(filters))
    if sort is not None:
        parts.append("sortBy=" + urllib.parse.quote(json.dumps(sort, separators=(",", ":")), safe=""))
    return "/api/v3/users?" + "&".join(parts)

CASES = [
    ("users_f_status_eq_active_admin", path(f("status", "=", ["active"])), ADMIN),
    ("users_f_status_eq_locked_admin", path(f("status", "=", ["locked"])), ADMIN),
    ("users_f_status_eq_deleted_admin", path(f("status", "=", ["deleted"])), ADMIN),
    ("users_f_status_eq_active_locked_admin", path(f("status", "=", ["active", "locked"])), ADMIN),
    ("users_f_status_not_active_admin", path(f("status", "!", ["active"])), ADMIN),
    ("users_f_status_not_locked_admin", path(f("status", "!", ["locked"])), ADMIN),
    ("users_f_status_not_active_locked_admin", path(f("status", "!", ["active", "locked"])), ADMIN),
    ("users_f_status_invalid_1_admin", path(f("status", "=", ["1"])), ADMIN),
    ("users_f_status_blank_admin", path(f("status", "=", [""])), ADMIN),
    ("users_f_status_space_admin", path(f("status", "=", [" active"])), ADMIN),
    ("users_f_status_dup_admin", path(f("status", "=", ["active", "active"])), ADMIN),
    ("users_f_status_star_admin", path(f("status", "*", [""])), ADMIN),
    ("users_f_status_tilde_admin", path(f("status", "~", ["active"])), ADMIN),
    ("users_f_status_empty_values_admin", path(f("status", "=", [])), ADMIN),
    ("users_f_login_eq_admin", path(f("login", "=", ["admin"])), ADMIN),
    ("users_f_login_eq_ref_member", path(f("login", "=", ["ref_member"])), ADMIN),
    ("users_f_login_eq_upper_admin", path(f("login", "=", ["ADMIN"])), ADMIN),
    ("users_f_login_eq_member_space_admin", path(f("login", "=", [" admin"])), ADMIN),
    ("users_f_login_not_admin", path(f("login", "!", ["admin"])), ADMIN),
    ("users_f_login_not_ref_member", path(f("login", "!", ["ref_member"])), ADMIN),
    ("users_f_login_contains_ref", path(f("login", "~", ["ref"])), ADMIN),
    ("users_f_login_contains_upper_ref", path(f("login", "~", ["REF"])), ADMIN),
    ("users_f_login_contains_ref_lang", path(f("login", "~", ["ref", "lang"])), ADMIN),
    ("users_f_login_contains_ref_member_words", path(f("login", "~", ["ref member"])), ADMIN),
    ("users_f_login_not_contains_ref", path(f("login", "!~", ["ref"])), ADMIN),
    ("users_f_login_not_contains_ref_member_words", path(f("login", "!~", ["ref member"])), ADMIN),
    ("users_f_login_eq_admin_ref_member", path(f("login", "=", ["admin", "ref_member"])), ADMIN),
    ("users_f_login_blank_admin", path(f("login", "=", [""])), ADMIN),
    ("users_f_login_contains_blank_admin", path(f("login", "~", [""])), ADMIN),
    ("users_f_login_star_admin", path(f("login", "*", [""])), ADMIN),
    ("users_f_login_double_star_admin", path(f("login", "**", ["admin"])), ADMIN),
    ("users_s_group_asc_admin", path(sort=[["group", "asc"]]), ADMIN),
    ("users_s_group_desc_admin", path(sort=[["group", "desc"]]), ADMIN),
    ("users_s_group_bad_dir_up_admin", path(sort=[["group", "up"]]), ADMIN),
    ("users_s_group_asc_status_active_admin", path(f("status", "=", ["active"]), sort=[["group", "asc"]]), ADMIN),
    ("users_s_group_asc_name_desc_admin", path(sort=[["group", "asc"], ["name", "desc"]]), ADMIN),
    ("users_s_custom_field_1_bad_admin", path(sort=[["customField1", "asc"]]), ADMIN),
    ("users_f_combo_status_active_login_contains_ref_admin", path([{"status": {"operator": "=", "values": ["active"]}}, {"login": {"operator": "~", "values": ["ref"]}}]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "users_status_login_group_sort", "cases": []}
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
