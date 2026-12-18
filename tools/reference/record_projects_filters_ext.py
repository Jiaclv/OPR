import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}

def enc(filters):
    raw = json.dumps(filters, separators=(",", ":"))
    return urllib.parse.quote(raw, safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters, extra="pageSize=20"):
    return "/api/v3/projects?" + extra + "&filters=" + enc(filters)

CASES = [
    ("proj_f_member_of_camel_eq_t_admin", path(f("memberOf", "=", ["t"])), ADMIN),
    ("proj_f_member_of_camel_eq_f_admin", path(f("memberOf", "=", ["f"])), ADMIN),
    ("proj_f_member_of_snake_eq_t_admin", path(f("member_of", "=", ["t"])), ADMIN),
    ("proj_f_member_of_snake_id_eq_t_admin", path(f("member_of_id", "=", ["t"])), ADMIN),
    ("proj_f_member_of_eq_t_member", path(f("memberOf", "=", ["t"])), MEMBER),
    ("proj_f_member_of_eq_f_member", path(f("memberOf", "=", ["f"])), MEMBER),
    ("proj_f_member_of_not_t_admin", path(f("memberOf", "!", ["t"])), ADMIN),
    ("proj_f_member_of_star_admin", path(f("memberOf", "*", [""])), ADMIN),
    ("proj_f_member_of_invalid_value_admin", path(f("memberOf", "=", ["yes"])), ADMIN),
    ("proj_f_member_of_upper_t_admin", path(f("memberOf", "=", ["T"])), ADMIN),
    ("proj_f_member_of_blank_admin", path(f("memberOf", "=", [""])), ADMIN),
    ("proj_f_member_of_dup_admin", path(f("memberOf", "=", ["t", "t"])), ADMIN),
    ("proj_f_member_of_multi_admin", path(f("memberOf", "=", ["t", "f"])), ADMIN),
    ("proj_f_principal_eq_5_admin", path(f("principal", "=", ["5"])), ADMIN),
    ("proj_f_principal_eq_4_admin", path(f("principal", "=", ["4"])), ADMIN),
    ("proj_f_principal_eq_6_admin", path(f("principal", "=", ["6"])), ADMIN),
    ("proj_f_principal_eq_1_admin", path(f("principal", "=", ["1"])), ADMIN),
    ("proj_f_principal_eq_8_admin", path(f("principal", "=", ["8"])), ADMIN),
    ("proj_f_principal_eq_5_8_admin", path(f("principal", "=", ["5", "8"])), ADMIN),
    ("proj_f_principal_not_5_admin", path(f("principal", "!", ["5"])), ADMIN),
    ("proj_f_principal_not_5_8_admin", path(f("principal", "!", ["5", "8"])), ADMIN),
    ("proj_f_principal_any_admin", path(f("principal", "*", [""])), ADMIN),
    ("proj_f_principal_none_admin", path(f("principal", "!*", [""])), ADMIN),
    ("proj_f_principal_invalid_999_admin", path(f("principal", "=", ["999"])), ADMIN),
    ("proj_f_principal_invalid_abc_admin", path(f("principal", "=", ["abc"])), ADMIN),
    ("proj_f_principal_invalid_deleted_admin", path(f("principal", "=", ["15"])), ADMIN),
    ("proj_f_principal_blank_admin", path(f("principal", "=", [""])), ADMIN),
    ("proj_f_principal_not_blank_admin", path(f("principal", "!", [""])), ADMIN),
    ("proj_f_principal_dup_admin", path(f("principal", "=", ["5", "5"])), ADMIN),
    ("proj_f_principal_space_5_admin", path(f("principal", "=", [" 5 "])), ADMIN),
    ("proj_f_principal_bad_op_tilde_admin", path(f("principal", "~", ["5"])), ADMIN),
    ("proj_f_principal_eq_5_member", path(f("principal", "=", ["5"])), MEMBER),
    ("proj_f_typeahead_two_terms_admin", path(f("typeahead", "**", ["ref p"])), ADMIN),
    ("proj_f_typeahead_single_term_admin", path(f("typeahead", "**", ["ref"])), ADMIN),
    ("proj_f_typeahead_multi_values_admin", path(f("typeahead", "**", ["ref", "p2"])), ADMIN),
    ("proj_f_typeahead_no_match_words_admin", path(f("typeahead", "**", ["ref zzz"])), ADMIN),
    ("proj_f_typeahead_caps_admin", path(f("typeahead", "**", ["REF P2"])), ADMIN),
    ("proj_f_typeahead_identifier_admin", path(f("typeahead", "**", ["ref-p1"])), ADMIN),
    ("proj_f_typeahead_word_project_admin", path(f("typeahead", "**", ["project"])), ADMIN),
    ("proj_f_typeahead_bad_op_tilde_admin", path(f("typeahead", "~", ["ref"])), ADMIN),
    ("proj_f_typeahead_bad_op_eq_admin", path(f("typeahead", "=", ["ref-p1"])), ADMIN),
    ("proj_f_typeahead_bad_op_not_admin", path(f("typeahead", "!", ["ref"])), ADMIN),
    ("proj_f_typeahead_bad_op_not_tilde_admin", path(f("typeahead", "!~", ["ref"])), ADMIN),
    ("proj_f_typeahead_blank_admin", path(f("typeahead", "**", [""])), ADMIN),
    ("proj_f_typeahead_space_admin", path(f("typeahead", "**", [" "])), ADMIN),
    ("proj_f_typeahead_empty_values_admin", path(f("typeahead", "**", [])), ADMIN),
    ("proj_f_visible_eq_1_admin", path(f("visible", "=", ["1"])), ADMIN),
    ("proj_f_visible_eq_2_admin", path(f("visible", "=", ["2"])), ADMIN),
    ("proj_f_visible_eq_4_admin", path(f("visible", "=", ["4"])), ADMIN),
    ("proj_f_visible_eq_5_admin", path(f("visible", "=", ["5"])), ADMIN),
    ("proj_f_visible_eq_6_admin", path(f("visible", "=", ["6"])), ADMIN),
    ("proj_f_visible_eq_7_admin", path(f("visible", "=", ["7"])), ADMIN),
    ("proj_f_visible_eq_8_admin", path(f("visible", "=", ["8"])), ADMIN),
    ("proj_f_visible_eq_16_admin", path(f("visible", "=", ["16"])), ADMIN),
    ("proj_f_visible_invalid_999_admin", path(f("visible", "=", ["999"])), ADMIN),
    ("proj_f_visible_invalid_abc_admin", path(f("visible", "=", ["abc"])), ADMIN),
    ("proj_f_visible_invalid_deleted_admin", path(f("visible", "=", ["15"])), ADMIN),
    ("proj_f_visible_blank_admin", path(f("visible", "=", [""])), ADMIN),
    ("proj_f_visible_empty_values_admin", path(f("visible", "=", [])), ADMIN),
    ("proj_f_visible_multi_admin", path(f("visible", "=", ["1", "6"])), ADMIN),
    ("proj_f_visible_multi_invalid_admin", path(f("visible", "=", ["1", "999"])), ADMIN),
    ("proj_f_visible_bad_op_not_admin", path(f("visible", "!", ["1"])), ADMIN),
    ("proj_f_visible_bad_op_star_admin", path(f("visible", "*", [""])), ADMIN),
    ("proj_f_visible_eq_4_member", path(f("visible", "=", ["4"])), MEMBER),
    ("proj_f_visible_eq_6_member", path(f("visible", "=", ["6"])), MEMBER),
    ("proj_f_combo_member_principal_visible_typeahead_admin", path([
        {"memberOf": {"operator": "=", "values": ["f"]}},
        {"principal": {"operator": "!", "values": ["5"]}},
        {"visible": {"operator": "=", "values": ["4"]}},
        {"typeahead": {"operator": "**", "values": ["ref"]}},
    ]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "projects_filters_ext", "cases": []}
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
