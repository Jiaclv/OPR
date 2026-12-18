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

def path(base, filters=None, sort=None, raw_filters=None, raw_sort=None, extra=None):
    parts = []
    if extra:
        parts.append(extra)
    if raw_filters is not None:
        parts.append("filters=" + urllib.parse.quote(raw_filters, safe=""))
    elif filters is not None:
        parts.append("filters=" + enc(filters))
    if raw_sort is not None:
        parts.append("sortBy=" + urllib.parse.quote(raw_sort, safe=""))
    elif sort is not None:
        parts.append("sortBy=" + enc(sort))
    query = "&".join(parts)
    return base + ("?" + query if query else "")

WP = "/api/v3/work_packages/14/available_assignees"
WP38 = "/api/v3/work_packages/38/available_assignees"
WS1 = "/api/v3/workspaces/1/available_assignees"
PJ1 = "/api/v3/projects/1/available_assignees"

CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

# base/default/empty
for name, p in [
    ("pa_wp14_default", WP),
    ("pa_wp38_default", WP38),
    ("pa_wp14_empty_filters", path(WP, filters=[])),
    ("pa_wp14_page_ignored", path(WP, extra="pageSize=1&offset=2")),
    ("pa_wp14_select_id", path(WP, extra="select=id")),
    ("pa_wp14_select_star", path(WP, extra="select=*")),
]:
    add(name, p)

# name filter
for name, p in [
    ("pa_name_eq", path(WP, filters=f("name", "=", ["OpenProject Admin"]))),
    ("pa_name_eq_lower", path(WP, filters=f("name", "=", ["openproject admin"]))),
    ("pa_name_not", path(WP, filters=f("name", "!", ["OpenProject Admin"]))),
    ("pa_name_contains", path(WP, filters=f("name", "~", ["Admin"]))),
    ("pa_name_contains_ref", path(WP, filters=f("name", "~", ["Ref"]))),
    ("pa_name_not_contains", path(WP, filters=f("name", "!~", ["Admin"]))),
    ("pa_name_blank", path(WP, filters=f("name", "=", [""]))),
    ("pa_name_blank_not", path(WP, filters=f("name", "!", [""]))),
    ("pa_name_blank_contains", path(WP, filters=f("name", "~", [""]))),
    ("pa_name_star_op", path(WP, filters=f("name", "**", ["Admin"]))),
    ("pa_name_multi_eq", path(WP, filters=f("name", "=", ["OpenProject Admin", "Ref Member"]))),
    ("pa_name_multi_not", path(WP, filters=f("name", "!", ["OpenProject Admin", "Ref Member"]))),
]:
    add(name, p)

# any_name_attribute / typeahead
for name, p in [
    ("pa_any_contains", path(WP, filters=f("anyNameAttribute", "~", ["admin"]))),
    ("pa_any_everywhere", path(WP, filters=f("anyNameAttribute", "**", ["admin"]))),
    ("pa_any_not_contains", path(WP, filters=f("anyNameAttribute", "!~", ["admin"]))),
    ("pa_any_eq_invalid", path(WP, filters=f("anyNameAttribute", "=", ["admin"]))),
    ("pa_any_blank", path(WP, filters=f("anyNameAttribute", "~", [""]))),
    ("pa_any_everywhere_blank", path(WP, filters=f("anyNameAttribute", "**", [""]))),
    ("pa_any_multi", path(WP, filters=f("anyNameAttribute", "~", ["admin", "ref"]))),
    ("pa_any_snake", path(WP, filters=f("any_name_attribute", "~", ["admin"]))),
    ("pa_typeahead_contains", path(WP, filters=f("typeahead", "~", ["admin"]))),
    ("pa_typeahead_everywhere", path(WP, filters=f("typeahead", "**", ["admin"]))),
    ("pa_typeahead_not_contains", path(WP, filters=f("typeahead", "!~", ["admin"]))),
    ("pa_typeahead_eq_invalid", path(WP, filters=f("typeahead", "=", ["admin"]))),
    ("pa_typeahead_blank", path(WP, filters=f("typeahead", "~", [""]))),
    ("pa_typeahead_empty_values", path(WP, filters=f("typeahead", "~", []))),
]:
    add(name, p)

# id filter
for name, p in [
    ("pa_id_eq4", path(WP, filters=f("id", "=", ["4"]))),
    ("pa_id_eq_me", path(WP, filters=f("id", "=", ["me"]))),
    ("pa_id_not4", path(WP, filters=f("id", "!", ["4"]))),
    ("pa_id_not_me", path(WP, filters=f("id", "!", ["me"]))),
    ("pa_id_eq15_invalid", path(WP, filters=f("id", "=", ["15"]))),
    ("pa_id_eq1_visible", path(WP, filters=f("id", "=", ["1"]))),
    ("pa_id_eq0_invalid", path(WP, filters=f("id", "=", ["0"]))),
    ("pa_id_eq_minus1_invalid", path(WP, filters=f("id", "=", ["-1"]))),
    ("pa_id_eq_abc_invalid", path(WP, filters=f("id", "=", ["abc"]))),
    ("pa_id_blank", path(WP, filters=f("id", "=", [""]))),
    ("pa_id_empty", path(WP, filters=f("id", "=", []))),
    ("pa_id_dup", path(WP, filters=f("id", "=", ["4", "4"]))),
    ("pa_id_multi", path(WP, filters=f("id", "=", ["4", "5"]))),
    ("pa_id_me_4", path(WP, filters=f("id", "=", ["me", "4"]))),
    ("pa_id_star_op", path(WP, filters=f("id", "*", [""]))),
    ("pa_id_none_op", path(WP, filters=f("id", "!*", [""]))),
    ("pa_id_space_value", path(WP, filters=f("id", "=", [" 4 "]))),
]:
    add(name, p)

# type filter
for name, p in [
    ("pa_type_user", path(WP, filters=f("type", "=", ["User"]))),
    ("pa_type_group", path(WP, filters=f("type", "=", ["Group"]))),
    ("pa_type_placeholder", path(WP, filters=f("type", "=", ["PlaceholderUser"]))),
    ("pa_type_not_user", path(WP, filters=f("type", "!", ["User"]))),
    ("pa_type_multi", path(WP, filters=f("type", "=", ["User", "Group"]))),
    ("pa_type_invalid", path(WP, filters=f("type", "=", ["Bogus"]))),
    ("pa_type_blank", path(WP, filters=f("type", "=", [""]))),
    ("pa_type_dup", path(WP, filters=f("type", "=", ["User", "User"]))),
    ("pa_type_minus1", path(WP, filters=f("type", "=", ["-1"]))),
    ("pa_type_star_op", path(WP, filters=f("type", "*", ["User"]))),
]:
    add(name, p)

# status filter
for name, p in [
    ("pa_status_1", path(WP, filters=f("status", "=", ["1"]))),
    ("pa_status_3", path(WP, filters=f("status", "=", ["3"]))),
    ("pa_status_active_invalid", path(WP, filters=f("status", "=", ["active"]))),
    ("pa_status_not1", path(WP, filters=f("status", "!", ["1"]))),
    ("pa_status_minus1", path(WP, filters=f("status", "=", ["-1"]))),
    ("pa_status_minus1_1", path(WP, filters=f("status", "=", ["-1", "1"]))),
    ("pa_status_not_minus1", path(WP, filters=f("status", "!", ["-1"]))),
    ("pa_status_star_invalid", path(WP, filters=f("status", "*", [""]))),
    ("pa_status_blank", path(WP, filters=f("status", "=", [""]))),
    ("pa_status_dup", path(WP, filters=f("status", "=", ["1", "1"]))),
    ("pa_status_9_invalid", path(WP, filters=f("status", "=", ["9"]))),
    ("pa_status_mixed_blank", path(WP, filters=f("status", "=", ["", "1"]))),
]:
    add(name, p)

# member filter
for name, p in [
    ("pa_member_eq1", path(WP, filters=f("member", "=", ["1"]))),
    ("pa_member_eq3", path(WP, filters=f("member", "=", ["3"]))),
    ("pa_member_eq999", path(WP, filters=f("member", "=", ["999"]))),
    ("pa_member_not1", path(WP, filters=f("member", "!", ["1"]))),
    ("pa_member_any", path(WP, filters=f("member", "*", [""]))),
    ("pa_member_none", path(WP, filters=f("member", "!*", [""]))),
    ("pa_member_badop", path(WP, filters=f("member", "~", ["1"]))),
    ("pa_member_blank", path(WP, filters=f("member", "=", [""]))),
    ("pa_member_abc", path(WP, filters=f("member", "=", ["abc"]))),
    ("pa_member_minus1", path(WP, filters=f("member", "=", ["-1"]))),
    ("pa_member_multi", path(WP, filters=f("member", "=", ["1", "3"]))),
    ("pa_member_dup", path(WP, filters=f("member", "=", ["1", "1"]))),
    ("pa_member_alias_membership", path(WP, filters=f("membership", "=", ["1"]))),
    ("pa_member_snake", path(WP, filters=f("member", "=", ["1"]))),
]:
    add(name, p)

# access_to_anything_in_project
for name, p in [
    ("pa_access_eq1", path(WP, filters=f("accessToAnythingInProject", "=", ["1"]))),
    ("pa_access_eq3", path(WP, filters=f("accessToAnythingInProject", "=", ["3"]))),
    ("pa_access_eq999_invalid", path(WP, filters=f("accessToAnythingInProject", "=", ["999"]))),
    ("pa_access_not1", path(WP, filters=f("accessToAnythingInProject", "!", ["1"]))),
    ("pa_access_any", path(WP, filters=f("accessToAnythingInProject", "*", [""]))),
    ("pa_access_none", path(WP, filters=f("accessToAnythingInProject", "!*", [""]))),
    ("pa_access_abc_invalid", path(WP, filters=f("accessToAnythingInProject", "=", ["abc"]))),
    ("pa_access_minus1", path(WP, filters=f("accessToAnythingInProject", "=", ["-1"]))),
    ("pa_access_blank", path(WP, filters=f("accessToAnythingInProject", "=", [""]))),
    ("pa_access_badop", path(WP, filters=f("accessToAnythingInProject", "~", ["1"]))),
    ("pa_access_snake", path(WP, filters=f("access_to_anything_in_project", "=", ["1"]))),
    ("pa_access_dup", path(WP, filters=f("accessToAnythingInProject", "=", ["1", "1"]))),
]:
    add(name, p)

# invitable_to_meeting_in_project
for name, p in [
    ("pa_invitable_eq1", path(WP, filters=f("invitableToMeetingInProject", "=", ["1"]))),
    ("pa_invitable_eq999_invalid", path(WP, filters=f("invitableToMeetingInProject", "=", ["999"]))),
    ("pa_invitable_not1", path(WP, filters=f("invitableToMeetingInProject", "!", ["1"]))),
    ("pa_invitable_any", path(WP, filters=f("invitableToMeetingInProject", "*", [""]))),
    ("pa_invitable_none", path(WP, filters=f("invitableToMeetingInProject", "!*", [""]))),
    ("pa_invitable_abc_invalid", path(WP, filters=f("invitableToMeetingInProject", "=", ["abc"]))),
    ("pa_invitable_minus1", path(WP, filters=f("invitableToMeetingInProject", "=", ["-1"]))),
    ("pa_invitable_blank", path(WP, filters=f("invitableToMeetingInProject", "=", [""]))),
    ("pa_invitable_badop", path(WP, filters=f("invitableToMeetingInProject", "~", ["1"]))),
    ("pa_invitable_snake", path(WP, filters=f("invitable_to_meeting_in_project", "=", ["1"]))),
]:
    add(name, p)

# mentionable_on_work_package / internal / message
for name, p in [
    ("pa_mention_wp_14", path(WP, filters=f("mentionableOnWorkPackage", "=", ["14"]))),
    ("pa_mention_wp_999_invalid", path(WP, filters=f("mentionableOnWorkPackage", "=", ["999"]))),
    ("pa_mention_wp_not14", path(WP, filters=f("mentionableOnWorkPackage", "!", ["14"]))),
    ("pa_mention_wp_mixed", path(WP, filters=f("mentionableOnWorkPackage", "=", ["14", "999"]))),
    ("pa_mention_wp_abc_invalid", path(WP, filters=f("mentionableOnWorkPackage", "=", ["abc"]))),
    ("pa_mention_wp_star", path(WP, filters=f("mentionableOnWorkPackage", "*", [""]))),
    ("pa_mention_wp_none", path(WP, filters=f("mentionableOnWorkPackage", "!*", [""]))),
    ("pa_mention_wp_blank", path(WP, filters=f("mentionableOnWorkPackage", "=", [""]))),
    ("pa_mention_wp_empty", path(WP, filters=f("mentionableOnWorkPackage", "=", []))),
    ("pa_mention_wp_snake", path(WP, filters=f("mentionable_on_work_package", "=", ["14"]))),
    ("pa_internal_wp_14", path(WP, filters=f("internalMentionableOnWorkPackage", "=", ["14"]))),
    ("pa_internal_wp_multi", path(WP, filters=f("internalMentionableOnWorkPackage", "=", ["1", "14"]))),
    ("pa_internal_wp_mixed_multi", path(WP, filters=f("internalMentionableOnWorkPackage", "=", ["14", "999"]))),
    ("pa_internal_wp_invalid_multi", path(WP, filters=f("internalMentionableOnWorkPackage", "=", ["999", "888"]))),
    ("pa_internal_wp_999_invalid", path(WP, filters=f("internalMentionableOnWorkPackage", "=", ["999"]))),
    ("pa_internal_wp_not14", path(WP, filters=f("internalMentionableOnWorkPackage", "!", ["14"]))),
    ("pa_internal_wp_star", path(WP, filters=f("internalMentionableOnWorkPackage", "*", [""]))),
    ("pa_internal_wp_empty", path(WP, filters=f("internalMentionableOnWorkPackage", "=", []))),
    ("pa_internal_wp_blank", path(WP, filters=f("internalMentionableOnWorkPackage", "=", [""]))),
    ("pa_internal_wp_snake", path(WP, filters=f("internal_mentionable_on_work_package", "=", ["14"]))),
    ("pa_mention_msg_1_invalid", path(WP, filters=f("mentionableOnMessage", "=", ["1"]))),
    ("pa_mention_msg_999_invalid", path(WP, filters=f("mentionableOnMessage", "=", ["999"]))),
    ("pa_mention_msg_not1_invalid", path(WP, filters=f("mentionableOnMessage", "!", ["1"]))),
    ("pa_mention_msg_empty", path(WP, filters=f("mentionableOnMessage", "=", []))),
    ("pa_mention_msg_star", path(WP, filters=f("mentionableOnMessage", "*", [""]))),
    ("pa_mention_msg_blank", path(WP, filters=f("mentionableOnMessage", "=", [""]))),
    ("pa_mention_msg_snake", path(WP, filters=f("mentionable_on_message", "=", ["1"]))),
]:
    add(name, p)

# unknown/malformed/combined errors
for name, p in [
    ("pa_bogus", path(WP, filters=f("bogus", "=", ["x"]))),
    ("pa_bogus_key", path(WP, filters=f("bogusKey", "=", ["x"]))),
    ("pa_custom_field", path(WP, filters=f("customField1", "=", ["x"]))),
    ("pa_malformed_filters", path(WP, raw_filters="abc")),
    ("pa_object_filters", path(WP, raw_filters='{"name":{"operator":"~","values":["Admin"]}}')),
    ("pa_two_bad_filters", path(WP, filters=[{"type": {"operator": "=", "values": ["Bogus"]}}, {"status": {"operator": "=", "values": ["active"]}}])),
    ("pa_bad_filter_bad_sort", path(WP, filters=f("type", "=", ["Bogus"]), sort=[["id", "asc"]])),
    ("pa_bad_filter_malformed_sort", path(WP, filters=f("type", "=", ["Bogus"]), raw_sort="abc")),
    ("pa_malformed_filters_bad_sort", path(WP, raw_filters="abc", sort=[["bogus", "asc"]])),
    ("pa_combined_name_type", path(WP, filters=[{"name": {"operator": "~", "values": ["Admin"]}}, {"type": {"operator": "=", "values": ["User"]}}])),
    ("pa_combined_type_invalid_name_valid", path(WP, filters=[{"type": {"operator": "=", "values": ["Bogus"]}}, {"name": {"operator": "~", "values": ["Admin"]}}])),
]:
    add(name, p)

# sorting
for name, p in [
    ("pa_sort_name_asc", path(WP, sort=[["name", "asc"]])),
    ("pa_sort_name_desc", path(WP, sort=[["name", "desc"]])),
    ("pa_sort_name_dup", path(WP, sort=[["name", "asc"], ["name", "desc"]])),
    ("pa_sort_id_invalid", path(WP, sort=[["id", "asc"]])),
    ("pa_sort_bogus_invalid", path(WP, sort=[["bogus", "asc"]])),
    ("pa_sort_created_invalid", path(WP, sort=[["createdAt", "asc"]])),
    ("pa_sort_first_invalid", path(WP, sort=[["firstName", "asc"]])),
    ("pa_sort_last_invalid", path(WP, sort=[["lastName", "asc"]])),
    ("pa_sort_mail_invalid", path(WP, sort=[["mail", "asc"]])),
    ("pa_sort_email_invalid", path(WP, sort=[["email", "asc"]])),
    ("pa_sort_baddir", path(WP, sort=[["name", "up"]])),
    ("pa_sort_malformed", path(WP, raw_sort="abc")),
    ("pa_sort_malformed_num", path(WP, raw_sort="123")),
    ("pa_sort_object_name", path(WP, raw_sort='{"name":"asc"}')),
    ("pa_sort_empty_array", path(WP, sort=[])),
    ("pa_sort_combo", path(WP, filters=f("name", "=", ["OpenProject Admin"]), sort=[["name", "asc"]])),
    ("pa_sort_multi_bad", path(WP, sort=[["name", "asc"], ["id", "desc"]])),
    ("pa_sort_malformed_both", path(WP, raw_filters="abc", raw_sort="abc")),
]:
    add(name, p)

# permissions/auth precedence
bad = f("bogus", "=", ["x"])
for name, p, h in [
    ("pa_wp_member_bad_filter", path(WP, filters=bad), MEMBER),
    ("pa_wp_outsider_bad_filter", path(WP, filters=bad), OUTSIDER),
    ("pa_wp_anon_bad_filter", path(WP, filters=bad), {}),
    ("pa_wp_expired_bad_filter", path(WP, filters=bad), EXPIRED),
    ("pa_wp_missing_bad_filter", path("/api/v3/work_packages/999/available_assignees", filters=bad), ADMIN),
    ("pa_wp_abc_bad_filter", path("/api/v3/work_packages/abc/available_assignees", filters=bad), ADMIN),
    ("pa_ws_member_bad_filter", path(WS1, filters=bad), MEMBER),
    ("pa_ws_outsider_bad_filter", path(WS1, filters=bad), OUTSIDER),
    ("pa_ws_anonymous", WS1, {}),
    ("pa_ws_missing_bad_filter", path("/api/v3/workspaces/999/available_assignees", filters=bad), ADMIN),
]:
    add(name, p, h)

# workspace/project aliases
for name, p in [
    ("pa_ws1_default", WS1),
    ("pa_pj1_default", PJ1),
    ("pa_ws1_filters_empty", path(WS1, filters=[])),
    ("pa_ws1_name_eq", path(WS1, filters=f("name", "=", ["OpenProject Admin"]))),
    ("pa_ws1_name_contains_ref", path(WS1, filters=f("name", "~", ["Ref"]))),
    ("pa_ws1_type_user", path(WS1, filters=f("type", "=", ["User"]))),
    ("pa_ws1_status_1", path(WS1, filters=f("status", "=", ["1"]))),
    ("pa_ws1_id_me", path(WS1, filters=f("id", "=", ["me"]))),
    ("pa_ws1_access_eq1", path(WS1, filters=f("accessToAnythingInProject", "=", ["1"]))),
    ("pa_ws1_mention_wp_14", path(WS1, filters=f("mentionableOnWorkPackage", "=", ["14"]))),
    ("pa_ws1_sort_name_desc", path(WS1, sort=[["name", "desc"]])),
    ("pa_ws1_sort_id_invalid", path(WS1, sort=[["id", "asc"]])),
    ("pa_ws1_combo", path(WS1, filters=f("name", "=", ["OpenProject Admin"]), sort=[["name", "asc"]])),
    ("pa_ws3_default", "/api/v3/workspaces/3/available_assignees"),
    ("pa_ws3_type_user", path("/api/v3/workspaces/3/available_assignees", filters=f("type", "=", ["User"]))),
    ("pa_ws3_sort_name_asc", path("/api/v3/workspaces/3/available_assignees", sort=[["name", "asc"]])),
    ("pa_ws1_page_ignored", path(WS1, extra="pageSize=5&offset=2")),
    ("pa_pj1_name_eq", path(PJ1, filters=f("name", "=", ["OpenProject Admin"]))),
    ("pa_pj1_sort_name_asc", path(PJ1, sort=[["name", "asc"]])),
]:
    add(name, p)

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
manifest = {"base_url": BASE, "tag": "available_assignees_filters", "cases": []}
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
