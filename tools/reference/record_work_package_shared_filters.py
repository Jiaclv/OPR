import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

ADMIN = bearer("ref_auth_admin")
MEMBER = bearer("ref_auth_member")
SHARE = bearer("ref_auth_share")

def enc(filters):
    raw = json.dumps(filters, separators=(",", ":"))
    return urllib.parse.quote(raw, safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters, base="/api/v3/work_packages", extra="pageSize=2"):
    return base + "?" + extra + "&filters=" + enc(filters)

CASES = [
    ("wp_swm_key_camel_admin", path(f("sharedWithMe", "=", ["t"])), ADMIN),
    ("wp_swm_key_snake_admin", path(f("shared_with_me", "=", ["t"])), ADMIN),
    ("wp_swm_eq_t_admin", path(f("sharedWithMe", "=", ["t"])), ADMIN),
    ("wp_swm_eq_f_admin", path(f("sharedWithMe", "=", ["f"])), ADMIN),
    ("wp_swm_not_t_admin", path(f("sharedWithMe", "!", ["t"])), ADMIN),
    ("wp_swm_not_f_admin", path(f("sharedWithMe", "!", ["f"])), ADMIN),
    ("wp_swm_invalid_value_admin", path(f("sharedWithMe", "=", ["yes"])), ADMIN),
    ("wp_swm_blank_admin", path(f("sharedWithMe", "=", [""])), ADMIN),
    ("wp_swm_bad_op_admin", path(f("sharedWithMe", "*", [""])), ADMIN),
    ("wp_swm_multi_admin", path(f("sharedWithMe", "=", ["t", "f"])), ADMIN),
    ("wp_swm_dup_admin", path(f("sharedWithMe", "=", ["t", "t"])), ADMIN),
    ("wp_swm_share_eq_t", path(f("sharedWithMe", "=", ["t"])), SHARE),
    ("wp_swm_share_eq_f", path(f("sharedWithMe", "=", ["f"])), SHARE),
    ("wp_swm_member_eq_t", path(f("sharedWithMe", "=", ["t"])), MEMBER),
    ("wp_aog_key_camel_admin", path(f("assigneeOrGroup", "=", ["4"])), ADMIN),
    ("wp_aog_key_snake_admin", path(f("assignee_or_group", "=", ["4"])), ADMIN),
    ("wp_aog_eq_4_admin", path(f("assigneeOrGroup", "=", ["4"])), ADMIN),
    ("wp_aog_eq_me_admin", path(f("assigneeOrGroup", "=", ["me"])), ADMIN),
    ("wp_aog_not_4_admin", path(f("assigneeOrGroup", "!", ["4"])), ADMIN),
    ("wp_aog_any_500_admin", path(f("assigneeOrGroup", "*", [""])), ADMIN),
    ("wp_aog_none_500_admin", path(f("assigneeOrGroup", "!*", [""])), ADMIN),
    ("wp_aog_eq_5_admin", path(f("assigneeOrGroup", "=", ["5"])), ADMIN),
    ("wp_aog_eq_4_5_admin", path(f("assigneeOrGroup", "=", ["4", "5"])), ADMIN),
    ("wp_aog_invalid_value_admin", path(f("assigneeOrGroup", "=", ["999"])), ADMIN),
    ("wp_aog_invalid_text_admin", path(f("assigneeOrGroup", "=", ["abc"])), ADMIN),
    ("wp_aog_blank_admin", path(f("assigneeOrGroup", "=", [""])), ADMIN),
    ("wp_aog_bad_op_admin", path(f("assigneeOrGroup", "~", ["4"])), ADMIN),
    ("wp_aog_dup_admin", path(f("assigneeOrGroup", "=", ["4", "4"])), ADMIN),
    ("wp_swu_key_camel_admin", path(f("sharedWithUser", "=", ["6"])), ADMIN),
    ("wp_swu_key_snake_admin", path(f("shared_with_user", "=", ["6"])), ADMIN),
    ("wp_swu_eq_5_admin", path(f("sharedWithUser", "=", ["5"])), ADMIN),
    ("wp_swu_eq_6_admin", path(f("sharedWithUser", "=", ["6"])), ADMIN),
    ("wp_swu_eq_5_6_admin", path(f("sharedWithUser", "=", ["5", "6"])), ADMIN),
    ("wp_swu_all_5_6_admin", path(f("sharedWithUser", "&=", ["5", "6"])), ADMIN),
    ("wp_swu_bad_op_not_admin", path(f("sharedWithUser", "!", ["6"])), ADMIN),
    ("wp_swu_any_invalid_values_admin", path(f("sharedWithUser", "*", [""])), ADMIN),
    ("wp_swu_none_invalid_op_admin", path(f("sharedWithUser", "!*", [""])), ADMIN),
    ("wp_swu_eq_me_admin", path(f("sharedWithUser", "=", ["me"])), ADMIN),
    ("wp_swu_invalid_value_admin", path(f("sharedWithUser", "=", ["999"])), ADMIN),
    ("wp_swu_invalid_text_admin", path(f("sharedWithUser", "=", ["abc"])), ADMIN),
    ("wp_swu_blank_admin", path(f("sharedWithUser", "=", [""])), ADMIN),
    ("wp_swu_bad_op_tilde_admin", path(f("sharedWithUser", "~", ["6"])), ADMIN),
    ("wp_swu_dup_admin", path(f("sharedWithUser", "=", ["6", "6"])), ADMIN),
    ("wp_swu_member_me", path(f("sharedWithUser", "=", ["me"])), MEMBER),
    ("wp_swu_member_eq_6", path(f("sharedWithUser", "=", ["6"])), MEMBER),
    ("wp_swu_ws3_admin_eq_6", path(f("sharedWithUser", "=", ["6"]), base="/api/v3/workspaces/3/work_packages"), ADMIN),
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
manifest = {"base_url": BASE, "tag": "work_package_shared_filters", "cases": []}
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
