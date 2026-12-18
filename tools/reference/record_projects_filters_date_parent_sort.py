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

def path(filters=None, sort=None, extra="pageSize=20"):
    parts = [extra]
    if filters is not None:
        parts.append("filters=" + enc(filters))
    if sort is not None:
        parts.append("sortBy=" + urllib.parse.quote(json.dumps(sort, separators=(",", ":")), safe=""))
    return "/api/v3/projects?" + "&".join(parts)

CASES = [
    ("proj_f_created_at_eq_d_16_admin", path(f("createdAt", "=d", ["2026-12-16"])), ADMIN),
    ("proj_f_created_at_eq_d_17_admin", path(f("createdAt", "=d", ["2026-12-17"])), ADMIN),
    ("proj_f_created_at_gt_d_16_admin", path(f("createdAt", ">d", ["2026-12-16"])), ADMIN),
    ("proj_f_created_at_gt_d_17_admin", path(f("createdAt", ">d", ["2026-12-17"])), ADMIN),
    ("proj_f_created_at_lt_d_17_admin", path(f("createdAt", "<d", ["2026-12-17"])), ADMIN),
    ("proj_f_created_at_between_d_16_admin", path(f("createdAt", "<>d", ["2026-12-16"])), ADMIN),
    ("proj_f_created_at_between_d_15_17_admin", path(f("createdAt", "<>d", ["2026-12-15", "2026-12-17"])), ADMIN),
    ("proj_f_created_at_between_blank_17_admin", path(f("createdAt", "<>d", ["", "2026-12-17"])), ADMIN),
    ("proj_f_created_at_between_15_blank_admin", path(f("createdAt", "<>d", ["2026-12-15", ""])), ADMIN),
    ("proj_f_created_at_between_blank_blank_admin", path(f("createdAt", "<>d", ["", ""])), ADMIN),
    ("proj_f_created_at_between_empty_values_admin", path(f("createdAt", "<>d", [])), ADMIN),
    ("proj_f_created_at_gt_d_blank_admin", path(f("createdAt", ">d", [""])), ADMIN),
    ("proj_f_created_at_lt_d_empty_admin", path(f("createdAt", "<d", [])), ADMIN),
    ("proj_f_created_at_eq_d_bad_admin", path(f("createdAt", "=d", ["bad"])), ADMIN),
    ("proj_f_created_at_eq_d_bad_plus_valid_admin", path(f("createdAt", "=d", ["bad", "2026-12-16"])), ADMIN),
    ("proj_f_created_at_between_valid_plus_bad_admin", path(f("createdAt", "<>d", ["2026-12-15", "bad"])), ADMIN),
    ("proj_f_created_at_bad_op_eq_admin", path(f("createdAt", "=", ["2026-12-16"])), ADMIN),
    ("proj_f_created_at_bad_op_tilde_admin", path(f("createdAt", "~", ["2026-12-16"])), ADMIN),
    ("proj_f_created_at_snake_eq_d_16_admin", path(f("created_at", "=d", ["2026-12-16"])), ADMIN),
    ("proj_f_created_at_eq_d_spaces_admin", path(f("createdAt", "=d", [" 2026-12-16 "])), ADMIN),
    ("proj_f_updated_at_eq_d_16_admin", path(f("updatedAt", "=d", ["2026-12-16"])), ADMIN),
    ("proj_f_updated_at_gt_d_16_admin", path(f("updatedAt", ">d", ["2026-12-16"])), ADMIN),
    ("proj_f_updated_at_gt_d_17_admin", path(f("updatedAt", ">d", ["2026-12-17"])), ADMIN),
    ("proj_f_updated_at_lt_d_17_admin", path(f("updatedAt", "<d", ["2026-12-17"])), ADMIN),
    ("proj_f_updated_at_between_d_16_admin", path(f("updatedAt", "<>d", ["2026-12-16"])), ADMIN),
    ("proj_f_updated_at_between_d_15_17_admin", path(f("updatedAt", "<>d", ["2026-12-15", "2026-12-17"])), ADMIN),
    ("proj_f_updated_at_blank_admin", path(f("updatedAt", "=d", [""])), ADMIN),
    ("proj_f_updated_at_bad_date_admin", path(f("updatedAt", "=d", ["2026-13-40"])), ADMIN),
    ("proj_f_updated_at_bad_op_eq_admin", path(f("updatedAt", "=", ["2026-12-16"])), ADMIN),
    ("proj_f_updated_at_snake_eq_d_16_admin", path(f("updated_at", "=d", ["2026-12-16"])), ADMIN),
    ("proj_f_parent_eq_1_admin", path(f("parent", "=", ["1"])), ADMIN),
    ("proj_f_parent_eq_1_member", path(f("parent", "=", ["1"])), MEMBER),
    ("proj_f_parent_eq_3_member", path(f("parent", "=", ["3"])), MEMBER),
    ("proj_f_parent_eq_999_admin", path(f("parent", "=", ["999"])), ADMIN),
    ("proj_f_parent_eq_abc_admin", path(f("parent", "=", ["abc"])), ADMIN),
    ("proj_f_parent_eq_minus1_admin", path(f("parent", "=", ["-1"])), ADMIN),
    ("proj_f_parent_not_minus1_admin", path(f("parent", "!", ["-1"])), ADMIN),
    ("proj_f_parent_not_1_admin", path(f("parent", "!", ["1"])), ADMIN),
    ("proj_f_parent_any_admin", path(f("parent", "*", [""])), ADMIN),
    ("proj_f_parent_none_admin", path(f("parent", "!*", [""])), ADMIN),
    ("proj_f_parent_blank_admin", path(f("parent", "=", [""])), ADMIN),
    ("proj_f_parent_not_blank_admin", path(f("parent", "!", [""])), ADMIN),
    ("proj_f_parent_dup_admin", path(f("parent", "=", ["1", "1"])), ADMIN),
    ("proj_f_parent_multi_admin", path(f("parent", "=", ["1", "2"])), ADMIN),
    ("proj_f_parent_space_admin", path(f("parent", "=", [" 1 "])), ADMIN),
    ("proj_f_parent_bad_op_tilde_admin", path(f("parent", "~", ["1"])), ADMIN),
    ("proj_f_parent_snake_id_eq_1_admin", path(f("parent_id", "=", ["1"])), ADMIN),
    ("proj_f_parent_mixed_invalid_admin", path(f("parent", "=", ["1", "abc"])), ADMIN),
    ("proj_f_parent_any_value_invalid_admin", path(f("parent", "*", ["999"])), ADMIN),
    ("proj_f_parent_none_with_value_admin", path(f("parent", "!*", ["1"])), ADMIN),
    ("proj_f_ancestor_eq_1_admin", path(f("ancestor", "=", ["1"])), ADMIN),
    ("proj_f_ancestor_eq_1_2_admin", path(f("ancestor", "=", ["1", "2"])), ADMIN),
    ("proj_f_ancestor_not_1_admin", path(f("ancestor", "!", ["1"])), ADMIN),
    ("proj_f_ancestor_not_1_2_admin", path(f("ancestor", "!", ["1", "2"])), ADMIN),
    ("proj_f_ancestor_eq_999_admin", path(f("ancestor", "=", ["999"])), ADMIN),
    ("proj_f_ancestor_dup_admin", path(f("ancestor", "=", ["1", "1"])), ADMIN),
    ("proj_f_ancestor_space_admin", path(f("ancestor", "=", [" 1 "])), ADMIN),
    ("proj_f_ancestor_not_1_member", path(f("ancestor", "!", ["1"])), MEMBER),
    ("proj_f_ancestor_invalid_abc_admin", path(f("ancestor", "=", ["abc"])), ADMIN),
    ("proj_f_ancestor_not_abc_admin", path(f("ancestor", "!", ["abc"])), ADMIN),
    ("proj_f_ancestor_blank_admin", path(f("ancestor", "=", [""])), ADMIN),
    ("proj_f_ancestor_empty_values_admin", path(f("ancestor", "=", [])), ADMIN),
    ("proj_f_ancestor_not_empty_values_admin", path(f("ancestor", "!", [])), ADMIN),
    ("proj_f_ancestor_bad_op_star_admin", path(f("ancestor", "*", [""])), ADMIN),
    ("proj_f_ancestor_bad_op_none_admin", path(f("ancestor", "!*", [""])), ADMIN),
    ("proj_f_ancestor_with_blank_value_admin", path(f("ancestor", "=", ["1", ""])), ADMIN),
    ("proj_f_ancestor_snake_id_eq_1_admin", path(f("ancestor_id", "=", ["1"])), ADMIN),
    ("proj_s_identifier_asc_admin", path(sort=[["identifier", "asc"]]), ADMIN),
    ("proj_s_identifier_desc_admin", path(sort=[["identifier", "desc"]]), ADMIN),
    ("proj_s_created_at_asc_admin", path(sort=[["createdAt", "asc"]]), ADMIN),
    ("proj_s_created_at_desc_admin", path(sort=[["createdAt", "desc"]]), ADMIN),
    ("proj_s_updated_at_asc_admin", path(sort=[["updatedAt", "asc"]]), ADMIN),
    ("proj_s_updated_at_desc_admin", path(sort=[["updatedAt", "desc"]]), ADMIN),
    ("proj_s_public_asc_admin", path(sort=[["public", "asc"]]), ADMIN),
    ("proj_s_lft_asc_admin", path(sort=[["lft", "asc"]]), ADMIN),
    ("proj_s_lft_desc_admin", path(sort=[["lft", "desc"]]), ADMIN),
    ("proj_s_typeahead_asc_admin", path(sort=[["typeahead", "asc"]]), ADMIN),
    ("proj_s_typeahead_desc_admin", path(sort=[["typeahead", "desc"]]), ADMIN),
    ("proj_s_id_asc_admin", path(sort=[["id", "asc"]]), ADMIN),
    ("proj_s_id_desc_admin", path(sort=[["id", "desc"]]), ADMIN),
    ("proj_s_name_asc_admin", path(sort=[["name", "asc"]]), ADMIN),
    ("proj_s_name_desc_admin", path(sort=[["name", "desc"]]), ADMIN),
    ("proj_s_multi_created_desc_identifier_asc_admin", path(sort=[["createdAt", "desc"], ["identifier", "asc"]]), ADMIN),
    ("proj_s_typeahead_desc_member_of_f_admin", path(f("memberOf", "=", ["f"]), sort=[["typeahead", "desc"]]), ADMIN),
    ("proj_s_created_at_desc_public_f_admin", path(f("public", "=", ["f"]), sort=[["createdAt", "desc"]]), ADMIN),
    ("proj_s_bad_key_bogus_admin", path(sort=[["bogus", "asc"]]), ADMIN),
    ("proj_s_bad_dir_identifier_up_admin", path(sort=[["identifier", "up"]]), ADMIN),
    ("proj_s_bad_dir_typeahead_up_admin", path(sort=[["typeahead", "up"]]), ADMIN),
    ("proj_s_snake_created_at_asc_admin", path(sort=[["created_at", "asc"]]), ADMIN),
    ("proj_s_snake_updated_at_asc_admin", path(sort=[["updated_at", "asc"]]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "projects_filters_date_parent_sort", "cases": []}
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
