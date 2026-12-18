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
        if isinstance(filters, str):
            parts.append("filters=" + filters)
        else:
            parts.append("filters=" + enc(filters))
    if raw_sort is not None:
        parts.append("sortBy=" + urllib.parse.quote(raw_sort, safe=""))
    elif sort is not None:
        parts.append("sortBy=" + enc(sort))
    return "/api/v3/meetings?" + "&".join(parts)

CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

# title
for name, key, op, values in [
    ("mf_title_tilde_week", "title", "~", ["week"]),
    ("mf_title_tilde_case", "title", "~", ["WEEK"]),
    ("mf_title_tilde_none", "title", "~", ["zzz"]),
    ("mf_title_tilde_multi_vals", "title", "~", ["week", "x"]),
    ("mf_title_tilde_tokens", "title", "~", ["week extra"]),
    ("mf_title_tilde_tokens_dup", "title", "~", ["week week"]),
    ("mf_title_tilde_two_vals", "title", "~", ["week", "extra"]),
    ("mf_title_tilde_pct", "title", "~", ["%"]),
    ("mf_title_tilde_under", "title", "~", ["_"]),
    ("mf_title_not_week", "title", "!~", ["week"]),
    ("mf_title_not_none", "title", "!~", ["zzz"]),
    ("mf_title_eq", "title", "=", ["week"]),
    ("mf_title_blank", "title", "~", [""]),
    ("mf_title_space", "title", "~", [" "]),
    ("mf_title_empty", "title", "~", []),
    ("mf_title_not_blank", "title", "!~", [""]),
    ("mf_title_star", "title", "*", ["week"]),
    ("mf_title_alias_id", "titleId", "~", ["week"]),
    ("mf_title_blank_mixed", "title", "~", ["", "week"]),
    ("mf_title_eq_blank", "title", "=", [""]),
]:
    add(name, path(f(key, op, values)))

# state
for name, key, op, values in [
    ("mf_state_open", "state", "=", ["open"]),
    ("mf_state_draft", "state", "=", ["draft"]),
    ("mf_state_closed", "state", "=", ["closed"]),
    ("mf_state_in_progress", "state", "=", ["in_progress"]),
    ("mf_state_0", "state", "=", ["0"]),
    ("mf_state_1", "state", "=", ["1"]),
    ("mf_state_5", "state", "=", ["5"]),
    ("mf_state_3", "state", "=", ["3"]),
    ("mf_state_minus1", "state", "=", ["-1"]),
    ("mf_state_not_open", "state", "!", ["open"]),
    ("mf_state_star", "state", "*", [""]),
    ("mf_state_none", "state", "!*", [""]),
    ("mf_state_multi", "state", "=", ["open", "closed"]),
    ("mf_state_invalid", "state", "=", ["bogus"]),
    ("mf_state_blank", "state", "=", [""]),
    ("mf_state_empty", "state", "=", []),
    ("mf_state_dup", "state", "=", ["open", "open"]),
    ("mf_state_dup_num", "state", "=", ["0", "0"]),
    ("mf_state_badop", "state", "~", ["open"]),
    ("mf_state_badop_bogus", "state", "~", ["bogus"]),
    ("mf_state_badop_blank", "state", "~", [""]),
    ("mf_state_blank_mixed", "state", "=", ["", "0"]),
    ("mf_state_not_blank_mixed", "state", "!", ["", "0"]),
    ("mf_state_minus1_0", "state", "=", ["-1", "0"]),
    ("mf_state_not_minus1", "state", "!", ["-1"]),
    ("mf_state_not0", "state", "!", ["0"]),
    ("mf_state_0_1", "state", "=", ["0", "1"]),
    ("mf_state_alias_bad", "stateId", "=", ["bogus"]),
    ("mf_state_alias_ok", "stateId", "=", ["0"]),
]:
    add(name, path(f(key, op, values)))

# type
for name, key, op, values in [
    ("mf_type_t", "type", "=", ["t"]),
    ("mf_type_f", "type", "=", ["f"]),
    ("mf_type_alias_id", "typeId", "=", ["t"]),
    ("mf_type_not_t", "type", "!", ["t"]),
    ("mf_type_not_f", "type", "!", ["f"]),
    ("mf_type_minus1", "type", "=", ["-1"]),
    ("mf_type_not_minus1", "type", "!", ["-1"]),
    ("mf_type_invalid", "type", "=", ["yes"]),
    ("mf_type_blank", "type", "=", [""]),
    ("mf_type_empty", "type", "=", []),
    ("mf_type_star", "type", "*", [""]),
    ("mf_type_multi", "type", "=", ["t", "f"]),
    ("mf_type_dup", "type", "=", ["t", "t"]),
    ("mf_type_blank_mixed", "type", "=", ["", "t"]),
    ("mf_type_f_blank", "type", "=", ["f", ""]),
    ("mf_type_not_blank_mixed", "type", "!", ["", "t"]),
    ("mf_type_badop", "type", "~", ["t"]),
    ("mf_type_badop_bogus", "type", "~", ["yes"]),
    ("mf_type_badop_blank", "type", "~", [""]),
]:
    add(name, path(f(key, op, values)))

# author
for name, key, op, values, headers in [
    ("mf_author_admin_1", "author_id", "=", ["1"], ADMIN),
    ("mf_author_admin_2", "author_id", "=", ["2"], ADMIN),
    ("mf_author_admin_3", "author_id", "=", ["3"], ADMIN),
    ("mf_author_admin_4", "author_id", "=", ["4"], ADMIN),
    ("mf_author_admin_5", "author_id", "=", ["5"], ADMIN),
    ("mf_author_admin_14", "author_id", "=", ["14"], ADMIN),
    ("mf_author_admin_15", "author_id", "=", ["15"], ADMIN),
    ("mf_author_admin_16", "author_id", "=", ["16"], ADMIN),
    ("mf_author_admin_999", "author_id", "=", ["999"], ADMIN),
    ("mf_author_admin_abc", "author_id", "=", ["abc"], ADMIN),
    ("mf_author_admin_4_4", "author_id", "=", ["4", "4"], ADMIN),
    ("mf_author_admin_4_5", "author_id", "=", ["4", "5"], ADMIN),
    ("mf_author_admin_4_abc", "author_id", "=", ["4", "abc"], ADMIN),
    ("mf_author_admin_minus1", "author_id", "=", ["-1"], ADMIN),
    ("mf_author_cast_4abc", "author_id", "=", ["4abc"], ADMIN),
    ("mf_author_cast_04", "author_id", "=", ["04"], ADMIN),
    ("mf_author_cast_space4", "author_id", "=", [" 4 "], ADMIN),
    ("mf_author_cast_4dot0", "author_id", "=", ["4.0"], ADMIN),
    ("mf_author_cast_plus4", "author_id", "=", ["+4"], ADMIN),
    ("mf_author_cast_4e0", "author_id", "=", ["4e0"], ADMIN),
    ("mf_author_cast_0", "author_id", "=", ["0"], ADMIN),
    ("mf_author_not4", "author_id", "!", ["4"], ADMIN),
    ("mf_author_not_blank", "author_id", "!", [""], ADMIN),
    ("mf_author_star", "author_id", "*", [""], ADMIN),
    ("mf_author_none", "author_id", "!*", [""], ADMIN),
    ("mf_author_blank", "author_id", "=", [""], ADMIN),
    ("mf_author_empty", "author_id", "=", [], ADMIN),
    ("mf_author_alias_camel", "authorId", "=", ["4"], ADMIN),
    ("mf_author_alias_plain", "author", "=", ["4"], ADMIN),
    ("mf_author_alias_extra_id", "author_id_id", "=", ["4"], ADMIN),
    ("mf_author_badop", "author_id", "~", ["4"], ADMIN),
    ("mf_author_member_4", "author_id", "=", ["4"], MEMBER),
    ("mf_author_member_5", "author_id", "=", ["5"], MEMBER),
    ("mf_author_member_6", "author_id", "=", ["6"], MEMBER),
    ("mf_author_member_7", "author_id", "=", ["7"], MEMBER),
    ("mf_author_member_9", "author_id", "=", ["9"], MEMBER),
    ("mf_author_member_1", "author_id", "=", ["1"], MEMBER),
    ("mf_author_member_not4", "author_id", "!", ["4"], MEMBER),
    ("mf_author_member_unsorted", "author_id", "=", ["9", "5"], MEMBER),
    ("mf_author_out_me", "author_id", "=", ["7"], OUTSIDER),
    ("mf_author_out_4", "author_id", "=", ["4"], OUTSIDER),
]:
    add(name, path(f(key, op, values)), headers)

# attended / invited
for tag, key in [("attended", "attended_user_id"), ("invited", "invited_user_id")]:
    cases = [
        ("4", "=", ["4"], ADMIN),
        ("5", "=", ["5"], ADMIN),
        ("999", "=", ["999"], ADMIN),
        ("abc", "=", ["abc"], ADMIN),
        ("minus1", "=", ["-1"], ADMIN),
        ("not4", "!", ["4"], ADMIN),
        ("not_abc", "!", ["abc"], ADMIN),
        ("star", "*", [""], ADMIN),
        ("none", "!*", [""], ADMIN),
        ("multi", "=", ["4", "5"], ADMIN),
        ("dup", "=", ["4", "4"], ADMIN),
        ("blank", "=", [""], ADMIN),
        ("empty", "=", [], ADMIN),
        ("badop", "~", ["4"], ADMIN),
        ("blank_mixed", "=", ["", "4"], ADMIN),
        ("not_blank", "!", [""], ADMIN),
        ("not_multi", "!", ["4", "5"], ADMIN),
        ("star_vals", "*", ["4"], ADMIN),
        ("unsorted", "=", ["5", "4"], ADMIN),
        ("member_4", "=", ["4"], MEMBER),
        ("member_5", "=", ["5"], MEMBER),
        ("member_7", "=", ["7"], MEMBER),
    ]
    for suffix, op, values, headers in cases:
        add("mf_" + tag + "_" + suffix, path(f(key, op, values)), headers)
    aliases = ["attendedUserId", "attendedUser", "attended_user_id_id"] if tag == "attended" else ["invitedUserId", "invitedUser", "invited_user_id_id"]
    for alias in aliases:
        add("mf_" + tag + "_alias_" + alias, path(f(alias, "=", ["4"])))

# dates_interval
for name, key, op, values in [
    ("mf_dates_basic", "dates_interval", "<>d", ["2026-12-01", "2026-12-31"]),
    ("mf_dates_camel", "datesInterval", "<>d", ["2026-12-18", "2027-01-10"]),
    ("mf_dates_alias_extra", "dates_interval_id", "<>d", ["2026-12-01", "2026-12-31"]),
    ("mf_dates_open_upper", "dates_interval", "<>d", ["", "2027-01-01"]),
    ("mf_dates_open_lower", "dates_interval", "<>d", ["2026-12-20", ""]),
    ("mf_dates_both_empty", "dates_interval", "<>d", ["", ""]),
    ("mf_dates_one_value", "dates_interval", "<>d", ["2026-12-01"]),
    ("mf_dates_reverse", "dates_interval", "<>d", ["2026-12-31", "2026-12-01"]),
    ("mf_dates_invalid", "dates_interval", "<>d", ["abc", "2026-12-31"]),
    ("mf_dates_invalid_day", "dates_interval", "<>d", ["2026-12-01", "2026-02-30"]),
    ("mf_dates_bad_second", "dates_interval", "<>d", ["2026-12-01", "abc"]),
    ("mf_dates_bad_third", "dates_interval", "<>d", ["2026-12-01", "2026-12-31", "abc"]),
    ("mf_dates_minus1", "dates_interval", "<>d", ["-1", "2026-12-31"]),
    ("mf_dates_blank", "dates_interval", "<>d", [""]),
    ("mf_dates_empty", "dates_interval", "<>d", []),
    ("mf_dates_badop", "dates_interval", "=d", ["2026-12-01"]),
    ("mf_dates_badop_blank", "dates_interval", "=d", [""]),
    ("mf_dates_badop_invalid", "dates_interval", "=d", ["abc"]),
    ("mf_dates_multi", "dates_interval", "<>d", ["2026-12-01", "2026-12-31", "2027-01-10"]),
]:
    add(name, path(f(key, op, values)))

# time validation only (result depends on NOW(), not persisted)
for name, key, op, values in [
    ("mf_time_eq", "time", "=", [""]),
    ("mf_time_tilde", "time", "~", [""]),
    ("mf_time_blank_op", "time", "", []),
    ("mf_time_star", "time", "*", [""]),
    ("mf_time_alias_bad", "timeId", "=", [""]),
]:
    add(name, path(f(key, op, values)))
add("mf_raw_time_missing_op", path(raw_filters='[{"time":{"values":[]}}]'))
add("mf_raw_time_null_op", path(raw_filters='[{"time":{"operator":null,"values":[]}}]'))
add("mf_raw_title_op_number", path(raw_filters='[{"title":{"operator":1,"values":["week"]}}]'))
add("mf_raw_author_op_number", path(raw_filters='[{"author_id":{"operator":1,"values":["4"]}}]'))

# combined filters / errors / pagination
add("mf_combo_project_title_type_state", path([
    {"project": {"operator": "=", "values": ["1"]}},
    {"title": {"operator": "~", "values": ["week"]}},
    {"type": {"operator": "=", "values": ["t"]}},
    {"state": {"operator": "=", "values": ["0"]}},
]))
add("mf_combo_author_dates", path([
    {"author_id": {"operator": "=", "values": ["4"]}},
    {"datesInterval": {"operator": "<>d", "values": ["2026-12-01", "2026-12-31"]}},
]))
add("mf_combo_dup_title", path([
    {"title": {"operator": "~", "values": ["week"]}},
    {"titleId": {"operator": "~", "values": ["zzz"]}},
]))
add("mf_combo_dup_state_invalid", path([
    {"state": {"operator": "=", "values": ["0"]}},
    {"stateId": {"operator": "=", "values": ["bogus"]}},
]))
add("mf_combo_invalid_two", path([
    {"state": {"operator": "~", "values": ["bogus"]}},
    {"title": {"operator": "=", "values": ["x"]}},
]))
add("mf_combo_invalid_sort", path(f("title", "~", ["week"]), sort=[["bogus", "asc"]]))
add("mf_combo_all_errors", path([
    {"state": {"operator": "~", "values": ["bogus"]}},
    {"bogus": {"operator": "=", "values": ["x"]}},
], sort=[["bogus", "asc"]]))
add("mf_combo_bad_malformed_sort", path(raw_filters=enc(f("title", "=", ["x"])), raw_sort="xyz"))
add("mf_combo_malformed_both", path(raw_filters="abc", raw_sort="xyz"))
add("mf_title_sort_time_asc", path(f("title", "~", ["week"]), sort=[["start_time", "asc"]]))
add("mf_title_page2", path(f("title", "~", ["week"]), extra="offset=2&pageSize=2"))
add("mf_author_member_page", path(f("author_id", "=", ["5"]), extra="pageSize=1"))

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
manifest = {"base_url": BASE, "tag": "meetings_filters", "cases": []}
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
