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

def enc(filters):
    raw = json.dumps(filters, separators=(",", ":"))
    return urllib.parse.quote(raw, safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters, base="/api/v3/work_packages", extra="pageSize=2"):
    return base + "?" + extra + "&filters=" + enc(filters)

CASES = [
    ("wp_anc_key_ancestor_admin", path(f("ancestor", "=", ["2"])), ADMIN),
    ("wp_anc_key_id_admin", path(f("ancestor_id", "=", ["2"])), ADMIN),
    ("wp_anc_eq_2_admin", path(f("ancestor", "=", ["2"])), ADMIN),
    ("wp_anc_eq_3_admin", path(f("ancestor", "=", ["3"])), ADMIN),
    ("wp_anc_eq_2_3_admin", path(f("ancestor", "=", ["2", "3"])), ADMIN),
    ("wp_anc_not_2_admin", path(f("ancestor", "!", ["2"])), ADMIN),
    ("wp_anc_invalid_value_admin", path(f("ancestor", "=", ["999"])), ADMIN),
    ("wp_anc_invalid_text_admin", path(f("ancestor", "=", ["abc"])), ADMIN),
    ("wp_anc_blank_admin", path(f("ancestor", "=", [""])), ADMIN),
    ("wp_anc_any_invalid_admin", path(f("ancestor", "*", [""])), ADMIN),
    ("wp_anc_none_invalid_admin", path(f("ancestor", "!*", [""])), ADMIN),
    ("wp_anc_tilde_invalid_admin", path(f("ancestor", "~", ["2"])), ADMIN),
    ("wp_anc_templated_admin", path(f("ancestor", "=", ["{id}"])), ADMIN),
    ("wp_anc_templated_and_id_admin", path(f("ancestor", "=", ["{id}", "2"])), ADMIN),
    ("wp_anc_dup_admin", path(f("ancestor", "=", ["2", "2"])), ADMIN),
    ("wp_anc_ws1_eq_2_admin", path(f("ancestor", "=", ["2"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_anc_member_eq_38", path(f("ancestor", "=", ["38"])), MEMBER),
    ("wp_anc_member_eq_2_invalid", path(f("ancestor", "=", ["2"])), MEMBER),
    ("wp_grp_key_camel_admin", path(f("memberOfGroup", "*", [""])), ADMIN),
    ("wp_grp_key_snake_admin", path(f("member_of_group", "*", [""])), ADMIN),
    ("wp_grp_any_admin", path(f("memberOfGroup", "*", [""])), ADMIN),
    ("wp_grp_none_admin", path(f("memberOfGroup", "!*", [""])), ADMIN),
    ("wp_grp_eq_1_invalid_admin", path(f("memberOfGroup", "=", ["1"])), ADMIN),
    ("wp_grp_not_1_invalid_admin", path(f("memberOfGroup", "!", ["1"])), ADMIN),
    ("wp_grp_blank_admin", path(f("memberOfGroup", "=", [""])), ADMIN),
    ("wp_grp_invalid_op_admin", path(f("memberOfGroup", "~", ["1"])), ADMIN),
    ("wp_grp_invalid_value_admin", path(f("memberOfGroup", "=", ["999"])), ADMIN),
    ("wp_role_key_camel_admin", path(f("assignedToRole", "=", ["5"])), ADMIN),
    ("wp_role_key_snake_admin", path(f("assigned_to_role", "=", ["5"])), ADMIN),
    ("wp_role_eq_5_admin", path(f("assignedToRole", "=", ["5"])), ADMIN),
    ("wp_role_eq_3_admin", path(f("assignedToRole", "=", ["3"])), ADMIN),
    ("wp_role_eq_4_invalid_admin", path(f("assignedToRole", "=", ["4"])), ADMIN),
    ("wp_role_eq_999_invalid_admin", path(f("assignedToRole", "=", ["999"])), ADMIN),
    ("wp_role_eq_5_3_admin", path(f("assignedToRole", "=", ["5", "3"])), ADMIN),
    ("wp_role_not_5_admin", path(f("assignedToRole", "!", ["5"])), ADMIN),
    ("wp_role_any_admin", path(f("assignedToRole", "*", [""])), ADMIN),
    ("wp_role_none_admin", path(f("assignedToRole", "!*", [""])), ADMIN),
    ("wp_role_blank_admin", path(f("assignedToRole", "=", [""])), ADMIN),
    ("wp_role_invalid_text_admin", path(f("assignedToRole", "=", ["abc"])), ADMIN),
    ("wp_role_invalid_op_admin", path(f("assignedToRole", "~", ["5"])), ADMIN),
    ("wp_role_dup_admin", path(f("assignedToRole", "=", ["5", "5"])), ADMIN),
    ("wp_role_ws1_eq_5_admin", path(f("assignedToRole", "=", ["5"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_role_member_eq_3", path(f("assignedToRole", "=", ["3"])), MEMBER),
    ("wp_role_member_eq_5", path(f("assignedToRole", "=", ["5"])), MEMBER),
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
manifest = {"base_url": BASE, "tag": "work_package_ancestor_group_role", "cases": []}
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
