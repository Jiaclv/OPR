import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
OUTSIDER = {"Authorization": "Bearer " + TOKENS["ref_auth_outsider"]}
EXPIRED = {"Authorization": "Bearer " + TOKENS["ref_auth_expired"]}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(wp="38", filters=None, sort=None, raw_filters=None, raw_sort=None, extra="pageSize=20"):
    parts = [extra] if extra else []
    if raw_filters is not None:
        parts.append("filters=" + urllib.parse.quote(raw_filters, safe=""))
    elif filters is not None:
        parts.append("filters=" + enc(filters))
    if raw_sort is not None:
        parts.append("sortBy=" + urllib.parse.quote(raw_sort, safe=""))
    elif sort is not None:
        parts.append("sortBy=" + enc(sort))
    query = "&".join(parts)
    return f"/api/v3/work_packages/{wp}/available_watchers" + ("?" + query if query else "")

CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

# filters on wp 38 (8 addable watchers) and wp 14 (admin only)
for name, p in [
    ("wf_wp38_default", path("38", extra="")),
    ("wf_wp38_empty_filters", path("38", filters=[])),
    ("wf_wp14_empty_filters", path("14", filters=[])),
    ("wf_wp38_name_eq_ref_member", path("38", filters=f("name", "=", ["Ref Member"]))),
    ("wf_wp38_name_eq_lower", path("38", filters=f("name", "=", ["ref member"]))),
    ("wf_wp38_name_not_ref_member", path("38", filters=f("name", "!", ["Ref Member"]))),
    ("wf_wp38_name_contains_ref", path("38", filters=f("name", "~", ["Ref"]))),
    ("wf_wp38_name_contains_lang", path("38", filters=f("name", "~", ["Lang"]))),
    ("wf_wp38_name_contains_zzz", path("38", filters=f("name", "~", ["zzz"]))),
    ("wf_wp38_name_not_contains_ref", path("38", filters=f("name", "!~", ["Ref"]))),
    ("wf_wp38_name_blank", path("38", filters=f("name", "=", [""]))),
    ("wf_wp38_name_star_op", path("38", filters=f("name", "**", ["Ref"]))),
    ("wf_wp38_name_gt_op", path("38", filters=f("name", ">", ["Ref"]))),
    ("wf_wp14_name_eq_admin", path("14", filters=f("name", "=", ["OpenProject Admin"]))),
    ("wf_wp14_name_eq_lower_admin", path("14", filters=f("name", "=", ["openproject admin"]))),
    ("wf_wp14_name_contains_admin", path("14", filters=f("name", "~", ["Admin"]))),
    ("wf_wp14_name_not_admin", path("14", filters=f("name", "!", ["OpenProject Admin"]))),
    ("wf_wp38_any_camel", path("38", filters=f("anyNameAttribute", "~", ["ref_member"]))),
    ("wf_wp38_any_snake", path("38", filters=f("any_name_attribute", "~", ["ref_member"]))),
    ("wf_wp38_any_everywhere", path("38", filters=f("anyNameAttribute", "**", ["ref_member"]))),
    ("wf_wp38_any_not_contains", path("38", filters=f("anyNameAttribute", "!~", ["ref_member"]))),
    ("wf_wp38_any_eq_invalid", path("38", filters=f("anyNameAttribute", "=", ["ref_member"]))),
    ("wf_wp38_any_blank", path("38", filters=f("anyNameAttribute", "~", [""]))),
    ("wf_wp38_any_contains_ref_lang", path("38", filters=f("anyNameAttribute", "~", ["ref_lang"]))),
    ("wf_wp38_status_active", path("38", filters=f("status", "=", ["active"]))),
    ("wf_wp38_status_locked", path("38", filters=f("status", "=", ["locked"]))),
    ("wf_wp38_status_deleted", path("38", filters=f("status", "=", ["deleted"]))),
    ("wf_wp38_status_registered", path("38", filters=f("status", "=", ["registered"]))),
    ("wf_wp38_status_active_locked", path("38", filters=f("status", "=", ["active", "locked"]))),
    ("wf_wp38_status_not_active", path("38", filters=f("status", "!", ["active"]))),
    ("wf_wp38_status_not_locked", path("38", filters=f("status", "!", ["locked"]))),
    ("wf_wp38_status_invalid", path("38", filters=f("status", "=", ["1"]))),
    ("wf_wp38_status_blank", path("38", filters=f("status", "=", [""]))),
    ("wf_wp38_status_dup", path("38", filters=f("status", "=", ["active", "active"]))),
    ("wf_wp38_status_star", path("38", filters=f("status", "*", [""]))),
    ("wf_wp38_status_tilde", path("38", filters=f("status", "~", ["active"]))),
    ("wf_wp38_login_eq_admin", path("38", filters=f("login", "=", ["admin"]))),
    ("wf_wp38_login_eq_ref_member", path("38", filters=f("login", "=", ["ref_member"]))),
    ("wf_wp14_login_eq_admin", path("14", filters=f("login", "=", ["admin"]))),
    ("wf_wp38_login_not_admin", path("38", filters=f("login", "!", ["admin"]))),
    ("wf_wp38_login_contains_ref", path("38", filters=f("login", "~", ["ref"]))),
    ("wf_wp38_login_contains_ref_lang", path("38", filters=f("login", "~", ["ref", "lang"]))),
    ("wf_wp38_login_contains_zzz", path("38", filters=f("login", "~", ["zzz"]))),
    ("wf_wp38_login_not_contains_ref", path("38", filters=f("login", "!~", ["ref"]))),
    ("wf_wp38_login_eq_admin_ref_member", path("38", filters=f("login", "=", ["admin", "ref_member"]))),
    ("wf_wp38_login_blank", path("38", filters=f("login", "=", [""]))),
    ("wf_wp38_login_star", path("38", filters=f("login", "*", [""]))),
    ("wf_wp38_member_eq_1", path("38", filters=f("member", "=", ["1"]))),
    ("wf_wp38_member_eq_2", path("38", filters=f("member", "=", ["2"]))),
    ("wf_wp38_member_eq_3", path("38", filters=f("member", "=", ["3"]))),
    ("wf_wp38_member_not_1", path("38", filters=f("member", "!", ["1"]))),
    ("wf_wp38_member_any", path("38", filters=f("member", "*", [""]))),
    ("wf_wp38_member_none", path("38", filters=f("member", "!*", [""]))),
    ("wf_wp38_member_eq_999", path("38", filters=f("member", "=", ["999"]))),
    ("wf_wp38_member_blank", path("38", filters=f("member", "=", [""]))),
    ("wf_wp38_member_text", path("38", filters=f("member", "=", ["abc"]))),
    ("wf_wp38_member_bad_op", path("38", filters=f("member", "~", ["1"]))),
    ("wf_wp38_member_dup", path("38", filters=f("member", "=", ["1", "1"]))),
    ("wf_wp38_member_alias_unknown", path("38", filters=f("member_of_project", "=", ["1"]))),
    ("wf_wp38_group_any", path("38", filters=f("group", "*", [""]))),
    ("wf_wp38_group_none", path("38", filters=f("group", "!*", [""]))),
    ("wf_wp38_group_eq_1_invalid", path("38", filters=f("group", "=", ["1"]))),
    ("wf_wp38_group_not_1_invalid", path("38", filters=f("group", "!", ["1"]))),
    ("wf_wp38_blocked_eq", path("38", filters=f("blocked", "=", ["blocked"]))),
    ("wf_wp38_blocked_not", path("38", filters=f("blocked", "!", ["blocked"]))),
    ("wf_wp38_blocked_invalid_value", path("38", filters=f("blocked", "=", ["abc"]))),
    ("wf_wp38_blocked_blank", path("38", filters=f("blocked", "=", [""]))),
    ("wf_wp38_blocked_bad_op", path("38", filters=f("blocked", "*", [""]))),
    ("wf_wp38_bogus_filter", path("38", filters=f("bogus", "=", ["x"]))),
    ("wf_wp38_bogus_filter_key", path("38", filters=f("bogus_key", "=", ["x"]))),
    ("wf_wp38_malformed_filters", path("38", raw_filters="abc")),
    ("wf_wp38_object_filters", path("38", raw_filters='{"name":{"operator":"~","values":["Ref"]}}')),
    ("wf_wp38_combined_status_login", path("38", filters=[{"status": {"operator": "=", "values": ["active"]}}, {"login": {"operator": "~", "values": ["ref"]}}])),
]:
    add(name, p)

# sorting
for name, p in [
    ("wf_sort_name_asc", path("38", sort=[["name", "asc"]])),
    ("wf_sort_name_desc", path("38", sort=[["name", "desc"]])),
    ("wf_sort_name_asc_id_desc", path("38", sort=[["name", "asc"], ["id", "desc"]])),
    ("wf_sort_id_asc", path("38", sort=[["id", "asc"]])),
    ("wf_sort_id_desc", path("38", sort=[["id", "desc"]])),
    ("wf_sort_login_asc", path("38", sort=[["login", "asc"]])),
    ("wf_sort_login_desc", path("38", sort=[["login", "desc"]])),
    ("wf_sort_firstname_asc", path("38", sort=[["firstName", "asc"]])),
    ("wf_sort_lastname_asc", path("38", sort=[["lastName", "asc"]])),
    ("wf_sort_mail_asc", path("38", sort=[["mail", "asc"]])),
    ("wf_sort_created_at_desc", path("38", sort=[["createdAt", "desc"]])),
    ("wf_sort_last_login_on_asc", path("38", sort=[["lastLoginOn", "asc"]])),
    ("wf_sort_group_asc", path("38", sort=[["group", "asc"]])),
    ("wf_sort_group_desc", path("38", sort=[["group", "desc"]])),
    ("wf_sort_group_bad_dir", path("38", sort=[["group", "up"]])),
    ("wf_sort_group_asc_name_desc", path("38", sort=[["group", "asc"], ["name", "desc"]])),
    ("wf_sort_custom_field_1", path("38", sort=[["customField1", "asc"]])),
    ("wf_sort_bogus", path("38", sort=[["bogus", "asc"]])),
    ("wf_sort_baddir", path("38", sort=[["name", "up"]])),
    ("wf_sort_malformed", path("38", raw_sort="abc")),
    ("wf_sort_empty_array", path("38", sort=[])),
    ("wf_sort_object", path("38", raw_sort='{"name":"asc"}')),
    ("wf_sort_dup", path("38", sort=[["name", "asc"], ["name", "desc"]])),
    ("wf_sort_page2", path("38", sort=[["name", "asc"]], extra="pageSize=3&offset=2")),
    ("wf_sort_page_oob", path("38", sort=[["name", "asc"]], extra="pageSize=3&offset=99")),
    ("wf_sort_filter_status_name", path("38", filters=f("status", "=", ["active"]), sort=[["name", "asc"]], extra="pageSize=5&offset=2")),
    ("wf_sort_filter_member_name", path("38", filters=f("member", "=", ["1"]), sort=[["name", "desc"]])),
    ("wf_sort_empty_filters_name", path("38", filters=[], sort=[["name", "asc"]])),
]:
    add(name, p)

# permission/auth precedence with invalid filter
bad = f("bogus", "=", ["x"])
for name, p, h in [
    ("wf_wp38_member_bad_filter", path("38", filters=bad), MEMBER),
    ("wf_wp38_outsider_bad_filter", path("38", filters=bad), OUTSIDER),
    ("wf_wp38_anon_bad_filter", path("38", filters=bad), {}),
    ("wf_wp38_expired_bad_filter", path("38", filters=bad), EXPIRED),
    ("wf_missing_bad_filter", path("999", filters=bad), ADMIN),
    ("wf_abc_bad_filter", path("abc", filters=bad), ADMIN),
    ("wf_wp38_member_bad_sort", path("38", sort=[["bogus", "asc"]]), MEMBER),
    ("wf_wp38_outsider_malformed_sort", path("38", raw_sort="abc"), OUTSIDER),
]:
    add(name, p, h)

names = [c[0] for c in CASES]
assert len(names) == len(set(names)), "duplicate case name"
assert len(names) == len({n.lower() for n in names}), "duplicate case-insensitive name"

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
manifest = {"base_url": BASE, "tag": "work_packages_available_watchers_filters", "cases": []}
with ThreadPoolExecutor(max_workers=4) as executor:
    results = list(executor.map(lambda item: call(item[1], item[2]), CASES))
for (name, path, headers), rec in zip(CASES, results):
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rec, fh, ensure_ascii=False, indent=2); fh.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as fh:
    json.dump(manifest, fh, ensure_ascii=False, indent=2); fh.write("\n")
print("cases:", len(manifest["cases"]))
