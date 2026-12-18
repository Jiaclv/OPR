import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
OUTSIDER = {"Authorization": "Bearer " + TOKENS["ref_auth_outsider"]}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters=None, sort=None, raw_filters=None, raw_sort=None, extra="pageSize=20"):
    parts = [extra]
    if raw_filters is not None:
        parts.append("filters=" + urllib.parse.quote(raw_filters, safe=""))
    elif filters is not None:
        parts.append("filters=" + enc(filters))
    if raw_sort is not None:
        parts.append("sortBy=" + urllib.parse.quote(raw_sort, safe=""))
    elif sort is not None:
        parts.append("sortBy=" + enc(sort))
    return "/api/v3/time_entries?" + "&".join(parts)

CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

# defaults / auth
add("te_default_admin", "/api/v3/time_entries?pageSize=20", ADMIN)
add("te_default_member", "/api/v3/time_entries?pageSize=20", MEMBER)
add("te_default_outsider", "/api/v3/time_entries?pageSize=20", OUTSIDER)
add("te_anonymous_filter", path(f("ongoing", "=", ["t"])), None)
add("te_empty_filters", path([]), ADMIN)
add("te_empty_filters_param", "/api/v3/time_entries?filters=", ADMIN)

# user filter
for name, key, op, values, hdr in [
    ("te_user_me", "user", "=", ["me"], ADMIN),
    ("te_user_5", "userId", "=", ["5"], ADMIN),
    ("te_user_4", "user_id", "=", ["4"], ADMIN),
    ("te_user_16", "user", "=", ["16"], ADMIN),
    ("te_user_multi", "user", "=", ["5", "6"], ADMIN),
    ("te_user_minus1", "user", "=", ["-1"], ADMIN),
    ("te_user_not5", "user", "!", ["5"], ADMIN),
    ("te_user_star", "user", "*", [""], ADMIN),
    ("te_user_none", "user", "!*", [""], ADMIN),
    ("te_user_member_5", "user", "=", ["5"], MEMBER),
    ("te_user_member_6", "user", "=", ["6"], MEMBER),
    ("te_user_member_me", "user", "=", ["me"], MEMBER),
    ("te_user_member_4", "user", "=", ["4"], MEMBER),
    ("te_user_member_7", "user", "=", ["7"], MEMBER),
    ("te_user_member_8", "user", "=", ["8"], MEMBER),
    ("te_user_out_me", "user", "=", ["me"], OUTSIDER),
    ("te_user_out_5", "user", "=", ["5"], OUTSIDER),
    ("te_user_out_minus1", "user", "=", ["-1"], OUTSIDER),
    ("te_user_1", "user", "=", ["1"], ADMIN),
    ("te_user_15", "user", "=", ["15"], ADMIN),
    ("te_user_999", "user", "=", ["999"], ADMIN),
    ("te_user_abc", "user", "=", ["abc"], ADMIN),
    ("te_user_dup", "user", "=", ["5", "5"], ADMIN),
    ("te_user_blank", "user", "=", [""], ADMIN),
    ("te_user_empty", "user", "=", [], ADMIN),
    ("te_user_space", "user", "=", [" "], ADMIN),
    ("te_user_badop", "user", "~", ["5"], ADMIN),
    ("te_user_badop_blank", "user", "~", [""], ADMIN),
    ("te_user_blank_mixed", "user", "=", ["", "5"], ADMIN),
    ("te_user_me_blank", "user", "=", ["", "me"], ADMIN),
    ("te_user_not_blank_mixed", "user", "!", ["", "5"], ADMIN),
    ("te_user_alias_snake_id", "user_id_id", "=", ["5"], ADMIN),
    ("te_user_alias_camel_id", "userIdId", "=", ["5"], ADMIN),
]:
    add(name, path(f(key, op, values)), hdr)

# entity id filter
for name, key, op, values in [
    ("te_eid_eq5", "entityId", "=", ["5"]),
    ("te_eid_not5", "entity_id", "!", ["5"]),
    ("te_eid_gte", "entityId", ">=", ["5"]),
    ("te_eid_lte", "entityId", "<=", ["5"]),
    ("te_eid_star", "entityId", "*", [""]),
    ("te_eid_none", "entityId", "!*", [""]),
    ("te_eid_minus1", "entityId", "=", ["-1"]),
    ("te_eid_multi", "entityId", "=", ["5", "6"]),
    ("te_eid_dup", "entityId", "=", ["5", "5"]),
    ("te_eid_plus", "entityId", "=", ["+5"]),
    ("te_eid_under", "entityId", "=", ["1_0"]),
    ("te_eid_space5", "entityId", "=", [" 5 "]),
    ("te_eid_abc", "entityId", "=", ["abc"]),
    ("te_eid_float", "entityId", "=", ["1.0"]),
    ("te_eid_blank", "entityId", "=", [""]),
    ("te_eid_empty", "entityId", "=", []),
    ("te_eid_space", "entityId", "=", [" "]),
    ("te_eid_badop", "entityId", "~", ["5"]),
    ("te_eid_badop_abc", "entityId", "~", ["abc"]),
    ("te_eid_star_value", "entityId", "*", ["abc"]),
    ("te_eid_none_blank", "entityId", "!*", [""]),
]:
    add(name, path(f(key, op, values)))

# entity type filter
for name, key, op, values in [
    ("te_etype_wp", "entityType", "=", ["WorkPackage"]),
    ("te_etype_meeting", "entity_type", "=", ["Meeting"]),
    ("te_etype_not_wp", "entityType", "!", ["WorkPackage"]),
    ("te_etype_star", "entityType", "*", [""]),
    ("te_etype_none", "entityType", "!*", [""]),
    ("te_etype_minus1", "entityType", "=", ["-1"]),
    ("te_etype_multi", "entityType", "=", ["WorkPackage", "Meeting"]),
    ("te_etype_blank_mixed", "entityType", "=", ["", "WorkPackage"]),
    ("te_etype_invalid", "entityType", "=", ["Project"]),
    ("te_etype_abc", "entityType", "=", ["abc"]),
    ("te_etype_blank", "entityType", "=", [""]),
    ("te_etype_empty", "entityType", "=", []),
    ("te_etype_dup", "entityType", "=", ["WorkPackage", "WorkPackage"]),
    ("te_etype_badop", "entityType", "~", ["WorkPackage"]),
    ("te_etype_badop_bogus", "entityType", "~", ["Bogus"]),
    ("te_etype_alias_id", "entityTypeId", "=", ["WorkPackage"]),
]:
    add(name, path(f(key, op, values)))

# project filter
for name, key, op, values in [
    ("te_proj_eq1", "project", "=", ["1"]),
    ("te_proj_eq3", "projectId", "=", ["3"]),
    ("te_proj_not1", "project_id", "!", ["1"]),
    ("te_proj_star", "project", "*", [""]),
    ("te_proj_none", "project", "!*", [""]),
    ("te_proj_minus1", "project", "=", ["-1"]),
    ("te_proj_dup", "project", "=", ["1", "1"]),
    ("te_proj_star_value", "project", "*", ["abc"]),
    ("te_proj_none_blank", "project", "!*", [""]),
    ("te_proj_ws", "project", "=", [" 1 "]),
    ("te_proj_plus", "project", "=", ["+1"]),
    ("te_proj_under", "project", "=", ["1_0"]),
    ("te_proj_alias_snake_id", "project_id_id", "=", ["1"]),
    ("te_proj_alias_cap", "Project", "=", ["1"]),
    ("te_proj_abc", "project", "=", ["abc"]),
    ("te_proj_blank", "project", "=", [""]),
    ("te_proj_empty", "project", "=", []),
    ("te_proj_float", "project", "=", ["1.0"]),
    ("te_proj_badop", "project", "~", ["1"]),
    ("te_proj_badop_blank", "project", "~", [""]),
]:
    add(name, path(f(key, op, values)))

# spent_on date filter
for name, key, op, values in [
    ("te_spent_on_date", "spentOn", "=d", ["2026-12-01"]),
    ("te_spent_gt_date", "spent_on", ">d", ["2026-12-01"]),
    ("te_spent_lt_date", "spentOn", "<d", ["2026-12-01"]),
    ("te_spent_between", "spent_on", "<>d", ["2026-12-01", "2026-12-31"]),
    ("te_spent_between_open", "spentOn", "<>d", ["", "2026-12-31"]),
    ("te_spent_eq_multi", "spentOn", "=d", ["2026-12-01", "2026-12-02"]),
    ("te_spent_eq_valid_blank", "spentOn", "=d", ["2026-12-01", ""]),
    ("te_spent_eq_blank_valid", "spentOn", "=d", ["", "2026-12-01"]),
    ("te_spent_eq_space_first", "spentOn", "=d", [" ", "2026-12-01"]),
    ("te_spent_gt_valid_blank", "spentOn", ">d", ["2026-12-01", ""]),
    ("te_spent_gt_blank_first", "spentOn", ">d", ["", "2026-12-01"]),
    ("te_spent_lt_blank_first", "spentOn", "<d", ["", "2026-12-01"]),
    ("te_spent_slash", "spentOn", "=d", ["2026/12/01"]),
    ("te_spent_shortday", "spentOn", "=d", ["2026-12-1"]),
    ("te_spent_tz", "spentOn", "=d", ["2026-12-01T10:00:00Z"]),
    ("te_spent_bad_date", "spentOn", "=d", ["abc"]),
    ("te_spent_bad_date_gt", "spentOn", ">d", ["notdate"]),
    ("te_spent_feb30", "spentOn", "=d", ["2026-02-30"]),
    ("te_spent_eq_bad_second", "spentOn", "=d", ["2026-12-01", "bad"]),
    ("te_spent_gt_multi_bad", "spentOn", ">d", ["2026-12-01", "bad"]),
    ("te_spent_between_both_empty", "spentOn", "<>d", ["", ""]),
    ("te_spent_blank_between", "spentOn", "<>d", [""]),
    ("te_spent_blank", "spentOn", "=d", [""]),
    ("te_spent_empty", "spentOn", "=d", []),
    ("te_spent_minus1", "spentOn", "=d", ["-1"]),
    ("te_spent_badop", "spentOn", "~", ["2026-12-01"]),
    ("te_spent_badop_blank", "spentOn", "~", [""]),
    ("te_spent_badop_abc", "spentOn", "~", ["abc"]),
    ("te_spent_t", "spentOn", "t", [""]),
    ("te_spent_w", "spentOn", "w", [""]),
    ("te_spent_t_abc", "spentOn", "t", ["abc"]),
    ("te_spent_t_empty", "spentOn", "t", []),
    ("te_spent_none", "spentOn", "!*", [""]),
    ("te_spent_none_value", "spentOn", "!*", ["abc"]),
    ("te_spent_tp_one", "spentOn", "t+", ["1"]),
    ("te_spent_tp_empty", "spentOn", "t+", []),
    ("te_spent_tp_blank", "spentOn", "t+", [""]),
    ("te_spent_tp_abc", "spentOn", "t+", ["abc"]),
    ("te_spent_tp_zero", "spentOn", "t+", ["0"]),
    ("te_spent_tp_under", "spentOn", "t+", ["1_0"]),
    ("te_spent_tp_float", "spentOn", "t+", ["1.5"]),
    ("te_spent_tp_space", "spentOn", "t+", [" 1 "]),
    ("te_spent_tp_multi_bad", "spentOn", "t+", ["1", "abc"]),
    ("te_spent_tp_multi", "spentOn", "t+", ["1", "2"]),
    ("te_spent_tm_one", "spentOn", "t-", ["1"]),
    ("te_spent_tm_abc", "spentOn", "t-", ["abc"]),
    ("te_spent_gttp_one", "spentOn", ">t+", ["1"]),
    ("te_spent_gttp_abc", "spentOn", ">t+", ["abc"]),
    ("te_spent_lttp_one", "spentOn", "<t+", ["1"]),
    ("te_spent_lttp_empty", "spentOn", "<t+", []),
    ("te_spent_gttm_one", "spentOn", ">t-", ["1"]),
    ("te_spent_gttm_float", "spentOn", ">t-", ["1.5"]),
    ("te_spent_lttm_one", "spentOn", "<t-", ["1"]),
    ("te_spent_lttm_space", "spentOn", "<t-", [" 1 "]),
    ("te_spent_alias_filter_id", "spentOnId", "=d", ["2026-12-01"]),
]:
    add(name, path(f(key, op, values)))

# created_at / updated_at datetime_past
for name, key, op, values in [
    ("te_created_eq", "createdAt", "=d", ["2026-12-01"]),
    ("te_created_eq_dt", "created_at", "=d", ["2026-12-01T10:00:00Z"]),
    ("te_created_gt", "createdAt", ">d", ["2026-12-01"]),
    ("te_created_lt", "created_at", "<d", ["2026-12-01"]),
    ("te_created_between", "createdAt", "<>d", ["2026-12-01", "2026-12-31"]),
    ("te_created_between_open", "created_at", "<>d", ["2026-12-01", ""]),
    ("te_created_gt_blank_first", "createdAt", ">d", ["", "2026-12-01"]),
    ("te_created_eq_blank_valid", "createdAt", "=d", ["", "2026-12-01"]),
    ("te_created_eq_valid_blank", "createdAt", "=d", ["2026-12-01", ""]),
    ("te_created_space_val", "createdAt", "=d", [" 2026-12-01 "]),
    ("te_created_t_minus_one", "createdAt", "t-", ["1"]),
    ("te_created_t_minus_empty", "createdAt", "t-", []),
    ("te_created_t_minus_blank", "createdAt", "t-", [""]),
    ("te_created_t_minus_abc", "createdAt", "t-", ["abc"]),
    ("te_created_t_minus_multi_bad", "createdAt", "t-", ["1", "abc"]),
    ("te_created_gt_tm_one", "created_at", ">t-", ["1"]),
    ("te_created_gt_tm_abc", "createdAt", ">t-", ["abc"]),
    ("te_created_lt_tm_one", "created_at", "<t-", ["1"]),
    ("te_created_lt_tm_float", "createdAt", "<t-", ["1.5"]),
    ("te_created_t", "createdAt", "t", [""]),
    ("te_created_t_abc", "createdAt", "t", ["abc"]),
    ("te_created_w", "createdAt", "w", [""]),
    ("te_created_tplus", "createdAt", "t+", ["1"]),
    ("te_created_none", "createdAt", "!*", [""]),
    ("te_created_bad", "createdAt", "=d", ["abc"]),
    ("te_created_bad_calendar", "createdAt", "=d", ["2026-13-99"]),
    ("te_created_gt_bad", "createdAt", ">d", ["abc"]),
    ("te_created_blank", "createdAt", "=d", [""]),
    ("te_created_empty", "createdAt", "=d", []),
    ("te_created_between_both_empty", "createdAt", "<>d", ["", ""]),
    ("te_created_badop", "createdAt", "~", ["x"]),
    ("te_created_alias_created_on", "created_on", "=d", ["2026-12-01"]),
    ("te_updated_eq_dt", "updatedAt", "=d", ["2026-12-01T10:00:00Z"]),
    ("te_updated_tm_one", "updatedAt", "t-", ["1"]),
    ("te_updated_tm_empty", "updatedAt", "t-", []),
    ("te_updated_tm_blank", "updatedAt", "t-", [""]),
    ("te_updated_tm_abc", "updatedAt", "t-", ["abc"]),
    ("te_updated_tm_float", "updatedAt", "t-", ["1.5"]),
    ("te_updated_tplus", "updatedAt", "t+", ["1"]),
    ("te_updated_none", "updatedAt", "!*", [""]),
    ("te_updated_bad", "updatedAt", "=d", ["abc"]),
    ("te_updated_gt_blank", "updatedAt", ">d", [""]),
    ("te_updated_eq_blank_valid", "updatedAt", "=d", ["", "2026-12-01"]),
    ("te_updated_between_open", "updatedAt", "<>d", ["2026-12-01", ""]),
    ("te_updated_between_both_empty", "updatedAt", "<>d", ["", ""]),
    ("te_updated_alias_updated_on", "updated_on", "=d", ["2026-12-01"]),
    ("te_updated_space_val", "updatedAt", "=d", [" 2026-12-01 "]),
]:
    add(name, path(f(key, op, values)))

# activity filter
for name, key, op, values in [
    ("te_act_1", "activity", "=", ["1"]),
    ("te_act_6", "activityId", "=", ["6"]),
    ("te_act_snake", "activity_id", "=", ["1"]),
    ("te_act_multi", "activity", "=", ["1", "2"]),
    ("te_act_not1", "activity", "!", ["1"]),
    ("te_act_star", "activity", "*", [""]),
    ("te_act_none", "activity", "!*", [""]),
    ("te_act_minus1", "activity", "=", ["-1"]),
    ("te_act_blank_mixed", "activity", "=", ["", "1"]),
    ("te_act_not_blank_mixed", "activity", "!", ["", "1"]),
    ("te_act_invalid", "activity", "=", ["99"]),
    ("te_act_abc", "activity", "=", ["abc"]),
    ("te_act_blank", "activity", "=", [""]),
    ("te_act_empty", "activity", "=", []),
    ("te_act_dup", "activity", "=", ["1", "1"]),
    ("te_act_badop", "activity", "~", ["1"]),
    ("te_act_alias_id", "activity_id_id", "=", ["1"]),
]:
    add(name, path(f(key, op, values)))

# ongoing filter
for name, key, op, values in [
    ("te_ongoing_eq_t", "ongoing", "=", ["t"]),
    ("te_ongoing_eq_f", "ongoing", "=", ["f"]),
    ("te_ongoing_not_t", "ongoing", "!", ["t"]),
    ("te_ongoing_not_f", "ongoing", "!", ["f"]),
    ("te_ongoing_minus1_eq", "ongoing", "=", ["-1"]),
    ("te_ongoing_minus1_not", "ongoing", "!", ["-1"]),
    ("te_ongoing_invalid", "ongoing", "=", ["yes"]),
    ("te_ongoing_blank", "ongoing", "=", [""]),
    ("te_ongoing_empty", "ongoing", "=", []),
    ("te_ongoing_star", "ongoing", "*", [""]),
    ("te_ongoing_multi", "ongoing", "=", ["t", "f"]),
    ("te_ongoing_dup", "ongoing", "=", ["t", "t"]),
    ("te_ongoing_blank_mixed", "ongoing", "=", ["", "t"]),
    ("te_ongoing_not_blank_mixed", "ongoing", "!", ["", "t"]),
    ("te_ongoing_eq_minus1_blank", "ongoing", "=", ["-1", ""]),
    ("te_ongoing_badop", "ongoing", "~", ["t"]),
    ("te_ongoing_badop_bogus", "ongoing", "~", ["yes"]),
]:
    add(name, path(f(key, op, values)))

# unknown and malformed filters
for name, key in [
    ("te_unknown_bogus", "bogus"),
    ("te_unknown_bogus_key", "bogus_key"),
    ("te_unknown_customField1", "customField1"),
    ("te_unknown_cf_1", "cf_1"),
    ("te_unknown_id", "id"),
    ("te_unknown_work_package", "workPackage"),
    ("te_unknown_spentTime", "spentTime"),
    ("te_unknown_membership", "membership"),
    ("te_unknown_type", "type"),
    ("te_unknown_email", "email"),
    ("te_unknown_trailing", "trailing_"),
    ("te_unknown_number", "1"),
]:
    add(name, path(f(key, "=", ["x"])))

for name, text in [
    ("te_raw_abc", "abc"),
    ("te_raw_object", "{}"),
    ("te_raw_empty_item", "[{}]"),
    ("te_raw_null_item", "[null]"),
    ("te_raw_not_array", '{"ongoing":{"operator":"=","values":["t"]}}'),
    ("te_raw_missing_op", '[{"ongoing":{"values":["t"]}}]'),
    ("te_raw_missing_values", '[{"ongoing":{"operator":"="}}]'),
    ("te_raw_null_op", '[{"ongoing":{"operator":null,"values":["t"]}}]'),
    ("te_raw_op_number", '[{"ongoing":{"operator":1,"values":["t"]}}]'),
    ("te_raw_unknown_op_number", '[{"bogus":{"operator":1,"values":["x"]}}]'),
    ("te_raw_values_str", '[{"ongoing":{"operator":"=","values":"t"}}]'),
    ("te_raw_values_num", '[{"entityId":{"operator":"=","values":[5]}}]'),
    ("te_raw_values_null", '[{"ongoing":{"operator":"=","values":null}}]'),
    ("te_raw_two_keys", '[{"ongoing":{"operator":"=","values":["t"]},"entityId":{"operator":"=","values":["5"]}}]'),
]:
    add(name, path(raw_filters=text))

# combinations
add("te_combo_two", path([{"project": {"operator": "=", "values": ["1"]}}, {"ongoing": {"operator": "=", "values": ["t"]}}]))
add("te_combo_dup", path([{"project": {"operator": "=", "values": ["1"]}}, {"ongoing": {"operator": "=", "values": ["t"]}}, {"projectId": {"operator": "!", "values": ["3"]}}]))
add("te_combo_dup_invalid_valid", path([{"project": {"operator": "~", "values": ["1"]}}, {"project": {"operator": "=", "values": ["1"]}}]))
add("te_combo_dup_valid_invalid", path([{"project": {"operator": "=", "values": ["1"]}}, {"project": {"operator": "~", "values": ["1"]}}]))
add("te_combo_multi_error", path([{"project": {"operator": "=", "values": ["abc"]}}, {"bogus": {"operator": "=", "values": ["x"]}}]))
add("te_combo_multi_error_sort", path([{"project": {"operator": "=", "values": ["abc"]}}, {"bogus": {"operator": "=", "values": ["x"]}}], [["bogus", "up"], ["nope", "asc"]]))
add("te_combo_malformed_both", path(raw_filters="abc") + "&sortBy=xyz")
add("te_combo_badfilter_malformed_sort", "/api/v3/time_entries?filters=" + enc(f("project", "=", ["abc"])) + "&sortBy=xyz")
add("te_combo_valid_bad_sort", path(f("ongoing", "=", ["t"]), [["name", "asc"]]))
add("te_combo_valid_sort", path(f("ongoing", "=", ["t"]), [["spent_on", "asc"]]))
add("te_combo_all_filters", path([
    {"user": {"operator": "=", "values": ["5"]}},
    {"entityId": {"operator": "=", "values": ["5"]}},
    {"entityType": {"operator": "=", "values": ["WorkPackage"]}},
    {"project": {"operator": "=", "values": ["1"]}},
    {"spentOn": {"operator": "=d", "values": ["2026-12-01"]}},
    {"createdAt": {"operator": "t-", "values": ["1"]}},
    {"updatedAt": {"operator": "t-", "values": ["1"]}},
    {"activity": {"operator": "=", "values": ["1"]}},
    {"ongoing": {"operator": "=", "values": ["t"]}},
]))
add("te_page_filter", path(f("ongoing", "=", ["t"]), extra="offset=2&pageSize=5"))

# sorting
for name, sort in [
    ("te_sort_id_asc", [["id", "asc"]]),
    ("te_sort_id_desc", [["id", "desc"]]),
    ("te_sort_hours_desc", [["hours", "desc"]]),
    ("te_sort_spent_on", [["spent_on", "asc"]]),
    ("te_sort_spentOn", [["spentOn", "desc"]]),
    ("te_sort_created_at", [["created_at", "asc"]]),
    ("te_sort_createdAt", [["createdAt", "desc"]]),
    ("te_sort_updated_at", [["updated_at", "desc"]]),
    ("te_sort_updatedAt", [["updatedAt", "asc"]]),
    ("te_sort_upper_alias_ID", [["ID", "desc"]]),
    ("te_sort_empty", []),
    ("te_sort_upper_dir", [["id", "ASC"]]),
    ("te_sort_multi", [["spent_on", "asc"], ["hours", "desc"], ["id", "asc"]]),
    ("te_sort_dup", [["id", "asc"], ["id", "desc"]]),
    ("te_sort_dup_bad_then_good", [["id", "up"], ["id", "asc"]]),
    ("te_sort_baddir_id", [["id", "up"]]),
    ("te_sort_baddir_hours", [["hours", "up"]]),
    ("te_sort_baddir_spent", [["spent_on", "up"]]),
    ("te_sort_baddir_created", [["created_at", "up"]]),
    ("te_sort_baddir_updated", [["updated_at", "up"]]),
    ("te_sort_baddir_created_on", [["created_on", "up"]]),
    ("te_sort_baddir_updatedOn", [["updatedOn", "up"]]),
    ("te_sort_unknown_bogus", [["bogus", "asc"]]),
    ("te_sort_unknown_name", [["name", "asc"]]),
    ("te_sort_unknown_cf1", [["cf_1", "asc"]]),
    ("te_sort_unknown_customField1", [["customField1", "asc"]]),
    ("te_sort_unknown_projectId", [["projectId", "asc"]]),
    ("te_sort_unknown_spentOnId", [["spentOnId", "asc"]]),
    ("te_sort_unknown_hoursId", [["hoursId", "asc"]]),
    ("te_sort_unknown_spentTime", [["spent_time", "asc"]]),
    ("te_sort_unknown_firstName", [["firstName", "asc"]]),
    ("te_sort_unknown_trailing", [["trailing_", "asc"]]),
    ("te_sort_unknown_baddir", [["bogus", "up"]]),
    ("te_sort_two_bad", [["bogus", "asc"], ["nope", "desc"]]),
    ("te_sort_bad_then_good", [["bogus", "asc"], ["id", "asc"]]),
    ("te_sort_good_then_bad", [["id", "asc"], ["bogus", "asc"]]),
]:
    add(name, path(None, sort))

for name, text in [
    ("te_sort_alias_createdOn", '{"createdOn":"asc"}'),
    ("te_sort_alias_updatedOn", '[["updatedOn","desc"]]'),
    ("te_sort_alias_created_on", '[["created_on","asc"]]'),
    ("te_sort_alias_updated_on", '[["updated_on","desc"]]'),
    ("te_sort_obj", '{"id":"asc"}'),
    ("te_sort_obj_empty", "{}"),
    ("te_sort_obj_bad", '{"id":"up"}'),
    ("te_sort_malformed_abc", "abc"),
    ("te_sort_malformed_num", '[["id",1]]'),
    ("te_sort_malformed_short", '[["id"]]'),
    ("te_sort_malformed_long", '[["id","asc","x"]]'),
    ("te_sort_malformed_null", "null"),
    ("te_sort_malformed_obj_num", '{"id":1}'),
]:
    add(name, path(raw_sort=text))
add("te_sort_empty_param", "/api/v3/time_entries?sortBy=", ADMIN)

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
manifest = {"base_url": BASE, "tag": "time_entries_filters_orders", "cases": []}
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
