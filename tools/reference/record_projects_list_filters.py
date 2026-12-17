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

def path(filters, extra="pageSize=20"):
    return "/api/v3/projects?" + extra + "&filters=" + enc(filters)

CASES = [
    ("proj_f_public_eq_t_admin", path(f("public", "=", ["t"])), ADMIN),
    ("proj_f_public_eq_f_admin", path(f("public", "=", ["f"])), ADMIN),
    ("proj_f_public_not_t_admin", path(f("public", "!", ["t"])), ADMIN),
    ("proj_f_public_not_f_admin", path(f("public", "!", ["f"])), ADMIN),
    ("proj_f_public_invalid_value_admin", path(f("public", "=", ["yes"])), ADMIN),
    ("proj_f_public_blank_admin", path(f("public", "=", [""])), ADMIN),
    ("proj_f_public_bad_op_admin", path(f("public", "*", [""])), ADMIN),
    ("proj_f_public_dup_admin", path(f("public", "=", ["t", "t"])), ADMIN),
    ("proj_f_public_multi_admin", path(f("public", "=", ["t", "f"])), ADMIN),
    ("proj_f_templated_eq_t_admin", path(f("templated", "=", ["t"])), ADMIN),
    ("proj_f_templated_eq_f_admin", path(f("templated", "=", ["f"])), ADMIN),
    ("proj_f_templated_not_t_admin", path(f("templated", "!", ["t"])), ADMIN),
    ("proj_f_templated_not_f_admin", path(f("templated", "!", ["f"])), ADMIN),
    ("proj_f_templated_invalid_value_admin", path(f("templated", "=", ["yes"])), ADMIN),
    ("proj_f_templated_blank_admin", path(f("templated", "=", [""])), ADMIN),
    ("proj_f_templated_bad_op_admin", path(f("templated", "*", [""])), ADMIN),
    ("proj_f_templated_dup_admin", path(f("templated", "=", ["f", "f"])), ADMIN),
    ("proj_f_favorited_eq_t_admin", path(f("favorited", "=", ["t"])), ADMIN),
    ("proj_f_favorited_eq_f_admin", path(f("favorited", "=", ["f"])), ADMIN),
    ("proj_f_favorited_not_t_admin", path(f("favorited", "!", ["t"])), ADMIN),
    ("proj_f_favorited_not_f_admin", path(f("favorited", "!", ["f"])), ADMIN),
    ("proj_f_favorited_invalid_value_admin", path(f("favorited", "=", ["yes"])), ADMIN),
    ("proj_f_favorited_blank_admin", path(f("favorited", "=", [""])), ADMIN),
    ("proj_f_favorited_bad_op_admin", path(f("favorited", "*", [""])), ADMIN),
    ("proj_f_favorited_dup_admin", path(f("favorited", "=", ["t", "t"])), ADMIN),
    ("proj_f_favored_eq_f_admin", path(f("favored", "=", ["f"])), ADMIN),
    ("proj_f_name_eq_admin", path(f("name", "=", ["Demo project"])), ADMIN),
    ("proj_f_name_eq_lower_admin", path(f("name", "=", ["demo project"])), ADMIN),
    ("proj_f_name_not_admin", path(f("name", "!", ["Demo project"])), ADMIN),
    ("proj_f_name_contains_admin", path(f("name", "~", ["ref"])), ADMIN),
    ("proj_f_name_not_contains_admin", path(f("name", "!~", ["ref"])), ADMIN),
    ("proj_f_name_any_invalid_admin", path(f("name", "**", ["ref p"])), ADMIN),
    ("proj_f_name_no_match_admin", path(f("name", "=", ["no match"])), ADMIN),
    ("proj_f_name_blank_admin", path(f("name", "=", [""])), ADMIN),
    ("proj_f_name_not_blank_admin", path(f("name", "!", [""])), ADMIN),
    ("proj_f_name_multi_admin", path(f("name", "=", ["Demo project", "Scrum project"])), ADMIN),
    ("proj_f_name_contains_multi_admin", path(f("name", "~", ["ref", "x"])), ADMIN),
    ("proj_f_status_eq_0_admin", path(f("projectStatusCode", "=", ["0"])), ADMIN),
    ("proj_f_status_eq_1_admin", path(f("projectStatusCode", "=", ["1"])), ADMIN),
    ("proj_f_status_eq_0_1_admin", path(f("projectStatusCode", "=", ["0", "1"])), ADMIN),
    ("proj_f_status_invalid_value_admin", path(f("projectStatusCode", "=", ["999"])), ADMIN),
    ("proj_f_status_invalid_text_admin", path(f("projectStatusCode", "=", ["abc"])), ADMIN),
    ("proj_f_status_blank_admin", path(f("projectStatusCode", "=", [""])), ADMIN),
    ("proj_f_status_not_0_admin", path(f("projectStatusCode", "!", ["0"])), ADMIN),
    ("proj_f_status_not_blank_admin", path(f("projectStatusCode", "!", [""])), ADMIN),
    ("proj_f_status_any_admin", path(f("projectStatusCode", "*", [""])), ADMIN),
    ("proj_f_status_none_admin", path(f("projectStatusCode", "!*", [""])), ADMIN),
    ("proj_f_status_bad_op_admin", path(f("projectStatusCode", "~", ["0"])), ADMIN),
    ("proj_f_status_key_snake_admin", path(f("project_status_code", "=", ["0"])), ADMIN),
    ("proj_f_id_eq_1_admin", path(f("id", "=", ["1"])), ADMIN),
    ("proj_f_id_eq_1_2_admin", path(f("id", "=", ["1", "2"])), ADMIN),
    ("proj_f_id_eq_999_admin", path(f("id", "=", ["999"])), ADMIN),
    ("proj_f_id_blank_admin", path(f("id", "=", [""])), ADMIN),
    ("proj_f_id_not_1_admin", path(f("id", "!", ["1"])), ADMIN),
    ("proj_f_id_any_invalid_admin", path(f("id", "*", [""])), ADMIN),
    ("proj_f_id_none_invalid_admin", path(f("id", "!*", [""])), ADMIN),
    ("proj_f_id_tilde_invalid_admin", path(f("id", "~", ["1"])), ADMIN),
    ("proj_f_id_invalid_text_admin", path(f("id", "=", ["abc"])), ADMIN),
    ("proj_f_id_dup_admin", path(f("id", "=", ["1", "1"])), ADMIN),
    ("proj_f_combo_admin", path([{"public": {"operator": "=", "values": ["f"]}}, {"id": {"operator": "=", "values": ["1"]}}]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "projects_list_filters", "cases": []}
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
