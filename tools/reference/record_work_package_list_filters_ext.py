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
    ("wp_list2_type_eq_1_admin", path(f("type", "=", ["1"])), ADMIN),
    ("wp_list2_type_not_1_admin", path(f("type", "!", ["1"])), ADMIN),
    ("wp_list2_type_eq_2_admin", path(f("type", "=", ["2"])), ADMIN),
    ("wp_list2_type_not_2_admin", path(f("type", "!", ["2"])), ADMIN),
    ("wp_list2_type_multi_admin", path(f("type", "=", ["1", "2"])), ADMIN),
    ("wp_list2_type_invalid_value_admin", path(f("type", "=", ["999"])), ADMIN),
    ("wp_list2_type_invalid_text_admin", path(f("type", "=", ["abc"])), ADMIN),
    ("wp_list2_type_blank_admin", path(f("type", "=", [""])), ADMIN),
    ("wp_list2_type_duplicate_admin", path(f("type", "=", ["1", "1"])), ADMIN),
    ("wp_list2_type_any_invalid_admin", path(f("type", "*", [""])), ADMIN),
    ("wp_list2_type_none_invalid_admin", path(f("type", "!*", [""])), ADMIN),
    ("wp_list2_type_bad_op_admin", path(f("type", "~", ["1"])), ADMIN),
    ("wp_list2_type_alias_id_admin", path(f("type_id", "=", ["1"])), ADMIN),
    ("wp_list2_type_ws1_not_2_admin", path(f("type", "!", ["2"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_list2_priority_eq_7_admin", path(f("priority", "=", ["7"])), ADMIN),
    ("wp_list2_priority_not_7_admin", path(f("priority", "!", ["7"])), ADMIN),
    ("wp_list2_priority_not_8_admin", path(f("priority", "!", ["8"])), ADMIN),
    ("wp_list2_priority_multi_admin", path(f("priority", "=", ["7", "8"])), ADMIN),
    ("wp_list2_priority_invalid_value_admin", path(f("priority", "=", ["999"])), ADMIN),
    ("wp_list2_priority_invalid_text_admin", path(f("priority", "=", ["abc"])), ADMIN),
    ("wp_list2_priority_blank_admin", path(f("priority", "=", [""])), ADMIN),
    ("wp_list2_priority_duplicate_admin", path(f("priority", "=", ["7", "7"])), ADMIN),
    ("wp_list2_priority_any_invalid_admin", path(f("priority", "*", [""])), ADMIN),
    ("wp_list2_priority_none_invalid_admin", path(f("priority", "!*", [""])), ADMIN),
    ("wp_list2_priority_bad_op_admin", path(f("priority", "~", ["7"])), ADMIN),
    ("wp_list2_priority_alias_id_admin", path(f("priority_id", "=", ["7"])), ADMIN),
    ("wp_list2_author_eq_4_admin", path(f("author", "=", ["4"])), ADMIN),
    ("wp_list2_author_not_4_admin", path(f("author", "!", ["4"])), ADMIN),
    ("wp_list2_author_me_admin", path(f("author", "=", ["me"])), ADMIN),
    ("wp_list2_author_not_me_admin", path(f("author", "!", ["me"])), ADMIN),
    ("wp_list2_author_multi_admin", path(f("author", "=", ["4", "5"])), ADMIN),
    ("wp_list2_author_invalid_value_admin", path(f("author", "=", ["999"])), ADMIN),
    ("wp_list2_author_invalid_text_admin", path(f("author", "=", ["abc"])), ADMIN),
    ("wp_list2_author_blank_admin", path(f("author", "=", [""])), ADMIN),
    ("wp_list2_author_duplicate_admin", path(f("author", "=", ["4", "4"])), ADMIN),
    ("wp_list2_author_any_invalid_admin", path(f("author", "*", [""])), ADMIN),
    ("wp_list2_author_none_invalid_admin", path(f("author", "!*", [""])), ADMIN),
    ("wp_list2_author_bad_op_admin", path(f("author", "~", ["4"])), ADMIN),
    ("wp_list2_author_alias_id_admin", path(f("author_id", "=", ["4"])), ADMIN),
    ("wp_list2_author_me_member", path(f("author", "=", ["me"])), MEMBER),
    ("wp_list2_author_eq_4_member_invalid", path(f("author", "=", ["4"])), MEMBER),
    ("wp_list2_status_o_admin", path(f("status", "o", [""])), ADMIN),
    ("wp_list2_status_o_value_admin", path(f("status", "o", ["1"])), ADMIN),
    ("wp_list2_status_to_do_admin", path(f("status", "to_do", [""])), ADMIN),
    ("wp_list2_status_in_progress_admin", path(f("status", "in_progress", [""])), ADMIN),
    ("wp_list2_status_closed_admin", path(f("status", "c", [""])), ADMIN),
    ("wp_list2_status_closed_values_admin", path(f("status", "c", ["1", "2"])), ADMIN),
    ("wp_list2_status_any_admin", path(f("status", "*", [""])), ADMIN),
    ("wp_list2_status_none_invalid_admin", path(f("status", "!*", [""])), ADMIN),
    ("wp_list2_status_tilde_invalid_admin", path(f("status", "~", [""])), ADMIN),
    ("wp_list2_status_eq_1_admin", path(f("status", "=", ["1"])), ADMIN),
    ("wp_list2_status_eq_1_2_admin", path(f("status", "=", ["1", "2"])), ADMIN),
    ("wp_list2_status_not_1_admin", path(f("status", "!", ["1"])), ADMIN),
    ("wp_list2_status_invalid_value_admin", path(f("status", "=", ["999"])), ADMIN),
    ("wp_list2_status_invalid_text_admin", path(f("status", "=", ["abc"])), ADMIN),
    ("wp_list2_status_blank_admin", path(f("status", "=", [""])), ADMIN),
    ("wp_list2_status_duplicate_admin", path(f("status", "=", ["1", "1"])), ADMIN),
    ("wp_list2_status_minus1_admin", path(f("status", "=", ["-1"])), ADMIN),
    ("wp_list2_status_alias_id_admin", path(f("status_id", "=", ["1"])), ADMIN),
    ("wp_list2_status_member_eq_1", path(f("status", "=", ["1"])), MEMBER),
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
manifest = {"base_url": BASE, "tag": "work_package_list_filters_ext", "cases": []}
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
