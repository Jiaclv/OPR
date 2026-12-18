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
SHARE = {"Authorization": "Bearer " + TOKENS["ref_auth_share"]}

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

PR = "/api/v3/principals"
CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))
def addf(name, filters=None, sort=None, headers=ADMIN, raw_filters=None, raw_sort=None, extra=None):
    add(name, path(PR, filters=filters, sort=sort, raw_filters=raw_filters, raw_sort=raw_sort, extra=extra), headers)

# base/default/pagination/auth
add("pr_admin_default", PR)
addf("pr_admin_empty_filters", filters=[])
addf("pr_admin_empty_filters_sort_empty", filters=[], sort=[])
add("pr_member_default", PR, MEMBER)
add("pr_outsider_default", PR, OUTSIDER)
add("pr_share_default", PR, SHARE)
add("pr_expired_default", PR, EXPIRED)
add("pr_anonymous", PR, {})
addf("pr_anonymous_bad_filter", filters=f("bogus", "=", ["x"]), headers={})
addf("pr_expired_bad_filter", filters=f("bogus", "=", ["x"]), headers=EXPIRED)
addf("pr_page2_size2", extra="pageSize=2&offset=2")
addf("pr_page1_size5", extra="pageSize=5&offset=1")
addf("pr_offset_beyond", extra="pageSize=5&offset=99")
addf("pr_member_page2_size3", extra="pageSize=3&offset=2", headers=MEMBER)

# name filter
for name, filters in [
    ("pr_name_eq_admin", f("name", "=", ["OpenProject Admin"])),
    ("pr_name_eq_admin_lower", f("name", "=", ["openproject admin"])),
    ("pr_name_eq_admin_upper", f("name", "=", ["OPENPROJECT ADMIN"])),
    ("pr_name_eq_multi", f("name", "=", ["OpenProject Admin", "Ref Member"])),
    ("pr_name_eq_missing", f("name", "=", ["No Such User"])),
    ("pr_name_not_admin", f("name", "!", ["OpenProject Admin"])),
    ("pr_name_not_multi", f("name", "!", ["OpenProject Admin", "Ref Member"])),
    ("pr_name_contains_ref", f("name", "~", ["Ref"])),
    ("pr_name_contains_ref_lower", f("name", "~", ["ref"])),
    ("pr_name_contains_admin", f("name", "~", ["Admin"])),
    ("pr_name_contains_missing", f("name", "~", ["zzzz"])),
    ("pr_name_contains_multi_values", f("name", "~", ["Ref", "Admin"])),
    ("pr_name_not_contains_ref", f("name", "!~", ["Ref"])),
    ("pr_name_not_contains_missing", f("name", "!~", ["zzzz"])),
    ("pr_name_eq_blank", f("name", "=", [""])),
    ("pr_name_not_blank", f("name", "!", [""])),
    ("pr_name_contains_blank", f("name", "~", [""])),
    ("pr_name_not_contains_blank", f("name", "!~", [""])),
    ("pr_name_eq_empty_values", f("name", "=", [])),
    ("pr_name_contains_empty_values", f("name", "~", [])),
    ("pr_name_badop", f("name", "**", ["Admin"])),
    ("pr_name_dup_values", f("name", "=", ["Ref Member", "Ref Member"])),
    ("pr_name_star_op", f("name", "*", ["Admin"])),
]:
    addf(name, filters=filters)

# any_name_attribute / typeahead
for name, filters in [
    ("pr_any_contains_admin", f("anyNameAttribute", "~", ["admin"])),
    ("pr_any_contains_ref_member", f("anyNameAttribute", "~", ["ref_member"])),
    ("pr_any_contains_mail_admin", f("anyNameAttribute", "~", ["admin@example.net"])),
    ("pr_any_everywhere_ref_member", f("anyNameAttribute", "**", ["ref_member"])),
    ("pr_any_everywhere_admin", f("anyNameAttribute", "**", ["admin"])),
    ("pr_any_everywhere_blank", f("anyNameAttribute", "**", [""])),
    ("pr_any_not_contains_admin", f("anyNameAttribute", "!~", ["admin"])),
    ("pr_any_contains_blank", f("anyNameAttribute", "~", [""])),
    ("pr_any_empty_values", f("anyNameAttribute", "~", [])),
    ("pr_any_everywhere_empty_values", f("anyNameAttribute", "**", [])),
    ("pr_any_not_contains_empty_values", f("anyNameAttribute", "!~", [])),
    ("pr_any_eq_invalid", f("anyNameAttribute", "=", ["admin"])),
    ("pr_any_multi_values", f("anyNameAttribute", "~", ["admin", "ref"])),
    ("pr_any_snake_alias", f("any_name_attribute", "~", ["admin"])),
    ("pr_typeahead_contains_ref", f("typeahead", "~", ["ref"])),
    ("pr_typeahead_contains_admin", f("typeahead", "~", ["admin"])),
    ("pr_typeahead_everywhere_member", f("typeahead", "**", ["ref_member"])),
    ("pr_typeahead_not_contains_ref", f("typeahead", "!~", ["ref"])),
    ("pr_typeahead_blank", f("typeahead", "~", [""])),
    ("pr_typeahead_empty_values", f("typeahead", "~", [])),
    ("pr_typeahead_eq_invalid", f("typeahead", "=", ["admin"])),
]:
    addf(name, filters=filters)
addf("pr_any_mail_member_viewer", filters=f("anyNameAttribute", "~", ["admin@example.net"]), headers=MEMBER)
addf("pr_any_mail_member_viewer_self", filters=f("anyNameAttribute", "~", ["ref_member"]), headers=MEMBER)

# type / status / id
for name, filters in [
    ("pr_type_user", f("type", "=", ["User"])),
    ("pr_type_group", f("type", "=", ["Group"])),
    ("pr_type_placeholder", f("type", "=", ["PlaceholderUser"])),
    ("pr_type_multi_user_group", f("type", "=", ["User", "Group"])),
    ("pr_type_not_user", f("type", "!", ["User"])),
    ("pr_type_not_group", f("type", "!", ["Group"])),
    ("pr_type_minus1", f("type", "=", ["-1"])),
    ("pr_type_not_minus1", f("type", "!", ["-1"])),
    ("pr_type_invalid", f("type", "=", ["Bogus"])),
    ("pr_type_blank", f("type", "=", [""])),
    ("pr_type_empty_values", f("type", "=", [])),
    ("pr_type_dup", f("type", "=", ["User", "User"])),
    ("pr_type_badop", f("type", "*", ["User"])),
    ("pr_status_1", f("status", "=", ["1"])),
    ("pr_status_3", f("status", "=", ["3"])),
    ("pr_status_5", f("status", "=", ["5"])),
    ("pr_status_not1", f("status", "!", ["1"])),
    ("pr_status_not3", f("status", "!", ["3"])),
    ("pr_status_minus1", f("status", "=", ["-1"])),
    ("pr_status_minus1_1", f("status", "=", ["-1", "1"])),
    ("pr_status_not_minus1", f("status", "!", ["-1"])),
    ("pr_status_active_invalid", f("status", "=", ["active"])),
    ("pr_status_9_invalid", f("status", "=", ["9"])),
    ("pr_status_blank", f("status", "=", [""])),
    ("pr_status_empty_values", f("status", "=", [])),
    ("pr_status_mixed_blank", f("status", "=", ["", "1"])),
    ("pr_status_dup", f("status", "=", ["1", "1"])),
    ("pr_status_badop_status", f("status", "~", ["active"])),
    ("pr_status_star_invalid", f("status", "*", [""])),
    ("pr_id_eq4", f("id", "=", ["4"])),
    ("pr_id_eq_me_admin", f("id", "=", ["me"])),
    ("pr_id_not4", f("id", "!", ["4"])),
    ("pr_id_eq5", f("id", "=", ["5"])),
    ("pr_id_eq15_deleted_invalid", f("id", "=", ["15"])),
    ("pr_id_eq0_invalid", f("id", "=", ["0"])),
    ("pr_id_eq_minus1_invalid", f("id", "=", ["-1"])),
    ("pr_id_eq_abc_invalid", f("id", "=", ["abc"])),
    ("pr_id_blank", f("id", "=", [""])),
    ("pr_id_empty_values", f("id", "=", [])),
    ("pr_id_dup", f("id", "=", ["4", "4"])),
    ("pr_id_multi_4_5", f("id", "=", ["4", "5"])),
    ("pr_id_me_4", f("id", "=", ["me", "4"])),
    ("pr_id_space_value", f("id", "=", [" 4 "])),
    ("pr_id_star_invalid", f("id", "*", [""])),
]:
    addf(name, filters=filters)
addf("pr_id_eq_me_member", filters=f("id", "=", ["me"]), headers=MEMBER)
addf("pr_id_eq_me_outsider", filters=f("id", "=", ["me"]), headers=OUTSIDER)
addf("pr_id_not_me_member", filters=f("id", "!", ["me"]), headers=MEMBER)

# member filter
for name, filters in [
    ("pr_member_eq1", f("member", "=", ["1"])),
    ("pr_member_eq3", f("member", "=", ["3"])),
    ("pr_member_eq_multi_1_3", f("member", "=", ["1", "3"])),
    ("pr_member_eq999", f("member", "=", ["999"])),
    ("pr_member_eq0", f("member", "=", ["0"])),
    ("pr_member_eq_minus1", f("member", "=", ["-1"])),
    ("pr_member_not1", f("member", "!", ["1"])),
    ("pr_member_not3", f("member", "!", ["3"])),
    ("pr_member_not_multi_1_3", f("member", "!", ["1", "3"])),
    ("pr_member_not999", f("member", "!", ["999"])),
    ("pr_member_star", f("member", "*", [""])),
    ("pr_member_none", f("member", "!*", [""])),
    ("pr_member_badop", f("member", "~", ["1"])),
    ("pr_member_blank", f("member", "=", [""])),
    ("pr_member_empty_values", f("member", "=", [])),
    ("pr_member_abc", f("member", "=", ["abc"])),
    ("pr_member_space_value", f("member", "=", [" 3 "])),
    ("pr_member_multi_mixed_1_abc", f("member", "=", ["1", "abc"])),
    ("pr_member_dup", f("member", "=", ["1", "1"])),
    ("pr_member_alias_membership", f("membership", "=", ["1"])),
]:
    addf(name, filters=filters)
addf("pr_member_member_viewer_eq3", filters=f("member", "=", ["3"]), headers=MEMBER)
addf("pr_member_member_viewer_eq1", filters=f("member", "=", ["1"]), headers=MEMBER)
addf("pr_member_outsider_eq3", filters=f("member", "=", ["3"]), headers=OUTSIDER)
addf("pr_member_outsider_eq1", filters=f("member", "=", ["1"]), headers=OUTSIDER)

# access_to_anything_in_project
for name, filters in [
    ("pr_access_eq1", f("accessToAnythingInProject", "=", ["1"])),
    ("pr_access_eq3", f("accessToAnythingInProject", "=", ["3"])),
    ("pr_access_eq_multi_1_3", f("accessToAnythingInProject", "=", ["1", "3"])),
    ("pr_access_eq999_invalid", f("accessToAnythingInProject", "=", ["999"])),
    ("pr_access_eq0_invalid", f("accessToAnythingInProject", "=", ["0"])),
    ("pr_access_eq_minus1", f("accessToAnythingInProject", "=", ["-1"])),
    ("pr_access_not1", f("accessToAnythingInProject", "!", ["1"])),
    ("pr_access_not3", f("accessToAnythingInProject", "!", ["3"])),
    ("pr_access_not_multi_1_3", f("accessToAnythingInProject", "!", ["1", "3"])),
    ("pr_access_not_minus1", f("accessToAnythingInProject", "!", ["-1"])),
    ("pr_access_star", f("accessToAnythingInProject", "*", [""])),
    ("pr_access_none", f("accessToAnythingInProject", "!*", [""])),
    ("pr_access_badop", f("accessToAnythingInProject", "~", ["1"])),
    ("pr_access_blank", f("accessToAnythingInProject", "=", [""])),
    ("pr_access_empty_values", f("accessToAnythingInProject", "=", [])),
    ("pr_access_abc_invalid", f("accessToAnythingInProject", "=", ["abc"])),
    ("pr_access_dup", f("accessToAnythingInProject", "=", ["1", "1"])),
    ("pr_access_space_value", f("accessToAnythingInProject", "=", [" 1 "])),
    ("pr_access_snake", f("access_to_anything_in_project", "=", ["1"])),
]:
    addf(name, filters=filters)
addf("pr_access_member_viewer_eq1", filters=f("accessToAnythingInProject", "=", ["1"]), headers=MEMBER)
addf("pr_access_member_viewer_eq3", filters=f("accessToAnythingInProject", "=", ["3"]), headers=MEMBER)
addf("pr_access_outsider_eq3", filters=f("accessToAnythingInProject", "=", ["3"]), headers=OUTSIDER)

# invitable_to_meeting_in_project
for name, filters in [
    ("pr_invitable_eq1", f("invitableToMeetingInProject", "=", ["1"])),
    ("pr_invitable_eq3", f("invitableToMeetingInProject", "=", ["3"])),
    ("pr_invitable_eq_multi_1_3", f("invitableToMeetingInProject", "=", ["1", "3"])),
    ("pr_invitable_eq999_invalid", f("invitableToMeetingInProject", "=", ["999"])),
    ("pr_invitable_eq_minus1", f("invitableToMeetingInProject", "=", ["-1"])),
    ("pr_invitable_not1", f("invitableToMeetingInProject", "!", ["1"])),
    ("pr_invitable_not3", f("invitableToMeetingInProject", "!", ["3"])),
    ("pr_invitable_star", f("invitableToMeetingInProject", "*", [""])),
    ("pr_invitable_none", f("invitableToMeetingInProject", "!*", [""])),
    ("pr_invitable_badop", f("invitableToMeetingInProject", "~", ["1"])),
    ("pr_invitable_blank", f("invitableToMeetingInProject", "=", [""])),
    ("pr_invitable_empty_values", f("invitableToMeetingInProject", "=", [])),
    ("pr_invitable_abc_invalid", f("invitableToMeetingInProject", "=", ["abc"])),
    ("pr_invitable_dup", f("invitableToMeetingInProject", "=", ["1", "1"])),
    ("pr_invitable_snake", f("invitable_to_meeting_in_project", "=", ["1"])),
]:
    addf(name, filters=filters)
addf("pr_invitable_member_viewer_eq1", filters=f("invitableToMeetingInProject", "=", ["1"]), headers=MEMBER)
addf("pr_invitable_member_viewer_eq3", filters=f("invitableToMeetingInProject", "=", ["3"]), headers=MEMBER)
addf("pr_invitable_outsider_eq3", filters=f("invitableToMeetingInProject", "=", ["3"]), headers=OUTSIDER)

# mentionable / internal mentionable / message
for name, filters in [
    ("pr_mention_wp14", f("mentionableOnWorkPackage", "=", ["14"])),
    ("pr_mention_wp38", f("mentionableOnWorkPackage", "=", ["38"])),
    ("pr_mention_wp_multi_14_38", f("mentionableOnWorkPackage", "=", ["14", "38"])),
    ("pr_mention_wp_14_999", f("mentionableOnWorkPackage", "=", ["14", "999"])),
    ("pr_mention_wp_38_999", f("mentionableOnWorkPackage", "=", ["38", "999"])),
    ("pr_mention_wp_999_invalid", f("mentionableOnWorkPackage", "=", ["999"])),
    ("pr_mention_wp_abc_invalid", f("mentionableOnWorkPackage", "=", ["abc"])),
    ("pr_mention_wp_not14", f("mentionableOnWorkPackage", "!", ["14"])),
    ("pr_mention_wp_not38", f("mentionableOnWorkPackage", "!", ["38"])),
    ("pr_mention_wp_not_multi_14_38", f("mentionableOnWorkPackage", "!", ["14", "38"])),
    ("pr_mention_wp_star_invalid", f("mentionableOnWorkPackage", "*", [""])),
    ("pr_mention_wp_none_invalid", f("mentionableOnWorkPackage", "!*", [""])),
    ("pr_mention_wp_badop", f("mentionableOnWorkPackage", "~", ["14"])),
    ("pr_mention_wp_blank", f("mentionableOnWorkPackage", "=", [""])),
    ("pr_mention_wp_empty_values", f("mentionableOnWorkPackage", "=", [])),
    ("pr_mention_wp_snake_alias", f("mentionable_on_work_package", "=", ["14"])),
    ("pr_internal_wp14", f("internalMentionableOnWorkPackage", "=", ["14"])),
    ("pr_internal_wp38", f("internalMentionableOnWorkPackage", "=", ["38"])),
    ("pr_internal_wp999_invalid", f("internalMentionableOnWorkPackage", "=", ["999"])),
    ("pr_internal_wp_multi_14_38", f("internalMentionableOnWorkPackage", "=", ["14", "38"])),
    ("pr_internal_wp_14_999", f("internalMentionableOnWorkPackage", "=", ["14", "999"])),
    ("pr_internal_wp_not14", f("internalMentionableOnWorkPackage", "!", ["14"])),
    ("pr_internal_wp_not38", f("internalMentionableOnWorkPackage", "!", ["38"])),
    ("pr_internal_wp_star_invalid", f("internalMentionableOnWorkPackage", "*", [""])),
    ("pr_internal_wp_none_invalid", f("internalMentionableOnWorkPackage", "!*", [""])),
    ("pr_internal_wp_blank", f("internalMentionableOnWorkPackage", "=", [""])),
    ("pr_internal_wp_empty_values", f("internalMentionableOnWorkPackage", "=", [])),
    ("pr_internal_wp_abc_invalid", f("internalMentionableOnWorkPackage", "=", ["abc"])),
    ("pr_internal_wp_snake_alias", f("internal_mentionable_on_work_package", "=", ["14"])),
    ("pr_message_eq1_invalid", f("mentionableOnMessage", "=", ["1"])),
    ("pr_message_eq999_invalid", f("mentionableOnMessage", "=", ["999"])),
    ("pr_message_not1_invalid", f("mentionableOnMessage", "!", ["1"])),
    ("pr_message_blank", f("mentionableOnMessage", "=", [""])),
    ("pr_message_empty_values", f("mentionableOnMessage", "=", [])),
    ("pr_message_star_invalid", f("mentionableOnMessage", "*", [""])),
    ("pr_message_none_invalid", f("mentionableOnMessage", "!*", [""])),
    ("pr_message_abc_invalid", f("mentionableOnMessage", "=", ["abc"])),
]:
    addf(name, filters=filters)
addf("pr_mention_wp_member_viewer_38", filters=f("mentionableOnWorkPackage", "=", ["38"]), headers=MEMBER)
addf("pr_mention_wp_member_viewer_14_invalid", filters=f("mentionableOnWorkPackage", "=", ["14"]), headers=MEMBER)
addf("pr_internal_wp_member_viewer_38", filters=f("internalMentionableOnWorkPackage", "=", ["38"]), headers=MEMBER)
addf("pr_mention_wp_outsider_38_invalid", filters=f("mentionableOnWorkPackage", "=", ["38"]), headers=OUTSIDER)

# unknown filters / malformed / combined errors
for name, filters in [
    ("pr_bogus", f("bogus", "=", ["x"])),
    ("pr_bogus_key", f("bogusKey", "=", ["x"])),
    ("pr_custom_field", f("customField1", "=", ["x"])),
    ("pr_two_bad_filters", [{"type": {"operator": "=", "values": ["Bogus"]}}, {"status": {"operator": "=", "values": ["active"]}}]),
    ("pr_three_bad_filters", [{"type": {"operator": "=", "values": ["Bogus"]}}, {"status": {"operator": "=", "values": ["active"]}}, {"bogus": {"operator": "=", "values": ["x"]}}]),
    ("pr_combined_name_type", [{"name": {"operator": "~", "values": ["Ref"]}}, {"type": {"operator": "=", "values": ["User"]}}]),
    ("pr_combined_type_status", [{"type": {"operator": "=", "values": ["User"]}}, {"status": {"operator": "=", "values": ["1"]}}]),
    ("pr_combined_name_type_status_id", [{"name": {"operator": "~", "values": ["Ref"]}}, {"type": {"operator": "=", "values": ["User"]}}, {"status": {"operator": "=", "values": ["1"]}}, {"id": {"operator": "=", "values": ["5", "6"]}}]),
    ("pr_combined_valid_and_invalid", [{"type": {"operator": "=", "values": ["Bogus"]}}, {"name": {"operator": "~", "values": ["Admin"]}}]),
    ("pr_combined_member_access", [{"member": {"operator": "=", "values": ["3"]}}, {"accessToAnythingInProject": {"operator": "=", "values": ["3"]}}]),
    ("pr_combined_member_access_invitable", [{"member": {"operator": "=", "values": ["1"]}}, {"accessToAnythingInProject": {"operator": "=", "values": ["1"]}}, {"invitableToMeetingInProject": {"operator": "=", "values": ["1"]}}]),
    ("pr_combined_member_name_sort", [{"member": {"operator": "=", "values": ["3"]}}, {"name": {"operator": "~", "values": ["Ref"]}}]),
    ("pr_filter_duplicate_key", [{"name": {"operator": "=", "values": ["OpenProject Admin"]}}, {"name": {"operator": "~", "values": ["Ref"]}}]),
]:
    addf(name, filters=filters)
addf("pr_malformed_filters", raw_filters="abc")
addf("pr_object_filters", raw_filters='{"name":{"operator":"~","values":["Admin"]}}')
addf("pr_bad_filter_bad_sort", filters=f("type", "=", ["Bogus"]), sort=[["id", "asc"]])
addf("pr_bad_filter_malformed_sort", filters=f("type", "=", ["Bogus"]), raw_sort="abc")
addf("pr_malformed_filters_bad_sort", raw_filters="abc", sort=[["bogus", "asc"]])
addf("pr_bad_filter_sort_baddir", filters=f("type", "=", ["Bogus"]), sort=[["name", "up"]])

# sorting / pagination combos
for name, sort in [
    ("pr_sort_name_asc", [["name", "asc"]]),
    ("pr_sort_name_desc", [["name", "desc"]]),
    ("pr_sort_name_dup_asc_desc", [["name", "asc"], ["name", "desc"]]),
    ("pr_sort_name_uppercase", [["name", "ASC"]]),
    ("pr_sort_id_invalid", [["id", "asc"]]),
    ("pr_sort_created_invalid", [["createdAt", "asc"]]),
    ("pr_sort_first_invalid", [["firstName", "asc"]]),
    ("pr_sort_last_invalid", [["lastName", "asc"]]),
    ("pr_sort_mail_invalid", [["mail", "asc"]]),
    ("pr_sort_email_invalid", [["email", "asc"]]),
    ("pr_sort_bogus_invalid", [["bogus", "asc"]]),
    ("pr_sort_baddir", [["name", "up"]]),
    ("pr_sort_multi_mixed", [["name", "asc"], ["id", "desc"]]),
    ("pr_sort_two_bad_orders", [["id", "asc"], ["bogus", "desc"]]),
    ("pr_sort_empty_array", []),
]:
    addf(name, sort=sort)
addf("pr_sort_object_name_asc", raw_sort='{"name":"asc"}')
addf("pr_sort_malformed", raw_sort="abc")
addf("pr_sort_malformed_num", raw_sort="123")
addf("pr_sort_name_page", sort=[["name", "asc"]], extra="pageSize=3&offset=2")
addf("pr_sort_name_desc_page", sort=[["name", "desc"]], extra="pageSize=4&offset=3")
addf("pr_filter_name_sort_desc_page", filters=f("name", "~", ["Ref"]), sort=[["name", "desc"]], extra="pageSize=4&offset=3")
addf("pr_filter_status_sort_asc", filters=f("status", "=", ["1"]), sort=[["name", "asc"]])
addf("pr_filter_member_sort_desc", filters=f("member", "=", ["3"]), sort=[["name", "desc"]])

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
manifest = {"base_url": BASE, "tag": "principals_filters", "cases": []}
with ThreadPoolExecutor(max_workers=4) as executor:
    results = list(executor.map(lambda item: call(item[1], item[2]), CASES))
for (name, path_value, headers), rec in zip(CASES, results):
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rec, fh, ensure_ascii=False, indent=2); fh.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as fh:
    json.dump(manifest, fh, ensure_ascii=False, indent=2); fh.write("\n")
print("cases:", len(manifest["cases"]))
