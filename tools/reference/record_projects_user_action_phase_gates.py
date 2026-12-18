import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
SHARE = {"Authorization": "Bearer " + TOKENS["ref_auth_share"]}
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

PR = "/api/v3/projects"
CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))
def addf(name, filters=None, sort=None, headers=ADMIN, raw_filters=None, raw_sort=None, extra=None):
    add(name, path(PR, filters=filters, sort=sort, raw_filters=raw_filters, raw_sort=raw_sort, extra=extra), headers)

# base / auth / paging
add("pug_admin_default", PR)
add("pug_member_default", PR, MEMBER)
add("pug_share_default", PR, SHARE)
add("pug_outsider_default", PR, OUTSIDER)
add("pug_anonymous", PR, {})
add("pug_expired", PR, EXPIRED)
addf("pug_anonymous_bad_filter", filters=f("userAction", "=", ["bogus"]), headers={})
addf("pug_expired_gate_filter", filters=f("project_start_gate_2", "=d", ["2027-01-13"]), headers=EXPIRED)

# start gate 2 =d / between / none
for name, filters, headers in [
    ("pug_sg2_eqd_0113_admin", f("project_start_gate_2", "=d", ["2027-01-13"]), ADMIN),
    ("pug_sg2_eqd_0112_admin", f("project_start_gate_2", "=d", ["2027-01-12"]), ADMIN),
    ("pug_sg2_eqd_0114_admin", f("project_start_gate_2", "=d", ["2027-01-14"]), ADMIN),
    ("pug_sg2_eqd_last_admin", f("project_start_gate_2", "=d", ["2027-02-23", "2027-01-13"]), ADMIN),
    ("pug_sg2_eqd_first_admin", f("project_start_gate_2", "=d", ["2027-01-13", "2027-02-23"]), ADMIN),
    ("pug_sg2_eqd_bad_second_admin", f("project_start_gate_2", "=d", ["2027-01-13", "bad"]), ADMIN),
    ("pug_sg3_eqd_0224_admin", f("project_start_gate_3", "=d", ["2027-02-24"]), ADMIN),
    ("pug_sg3_eqd_0225_admin", f("project_start_gate_3", "=d", ["2027-02-25"]), ADMIN),
    ("pug_sg4_eqd_0421_admin", f("project_start_gate_4", "=d", ["2027-04-21"]), ADMIN),
    ("pug_sg4_eqd_0504_admin", f("project_start_gate_4", "=d", ["2027-05-04"]), ADMIN),
    ("pug_sg2_between_same_admin", f("project_start_gate_2", "<>d", ["2027-01-13", "2027-01-13"]), ADMIN),
    ("pug_sg2_between_range_admin", f("project_start_gate_2", "<>d", ["2027-01-01", "2027-01-31"]), ADMIN),
    ("pug_sg2_between_exclude_admin", f("project_start_gate_2", "<>d", ["2027-02-01", "2027-02-28"]), ADMIN),
    ("pug_sg2_between_blank_end_admin", f("project_start_gate_2", "<>d", ["2027-01-13", ""]), ADMIN),
    ("pug_sg2_between_blank_start_admin", f("project_start_gate_2", "<>d", ["", "2027-01-13"]), ADMIN),
    ("pug_sg2_between_blank_blank_admin", f("project_start_gate_2", "<>d", ["", ""]), ADMIN),
    ("pug_sg2_between_empty_admin", f("project_start_gate_2", "<>d", []), ADMIN),
    ("pug_sg2_none_blank_admin", f("project_start_gate_2", "!*", [""]), ADMIN),
    ("pug_sg2_none_empty_admin", f("project_start_gate_2", "!*", []), ADMIN),
    ("pug_sg2_bad_op_eq_admin", f("project_start_gate_2", "=", ["2027-01-13"]), ADMIN),
    ("pug_sg2_bad_op_tilde_admin", f("project_start_gate_2", "~", ["2027-01-13"]), ADMIN),
    ("pug_sg2_bad_date_admin", f("project_start_gate_2", "=d", ["notdate"]), ADMIN),
    ("pug_sg2_bad_date_13_40_admin", f("project_start_gate_2", "=d", ["2026-13-40"]), ADMIN),
    ("pug_sg2_blank_admin", f("project_start_gate_2", "=d", [""]), ADMIN),
    ("pug_sg2_empty_values_admin", f("project_start_gate_2", "=d", []), ADMIN),
    ("pug_sg1_eqd_admin", f("project_start_gate_1", "=d", ["2026-12-16"]), ADMIN),
    ("pug_fg1_eqd_admin", f("project_finish_gate_1", "=d", ["2027-01-12"]), ADMIN),
    ("pug_fg2_eqd_admin", f("project_finish_gate_2", "=d", ["2027-02-23"]), ADMIN),
    ("pug_fg3_eqd_admin", f("project_finish_gate_3", "=d", ["2027-04-20"]), ADMIN),
    ("pug_fg4_eqd_admin", f("project_finish_gate_4", "=d", ["2027-05-04"]), ADMIN),
    ("pug_sg99_eqd_admin", f("project_start_gate_99", "=d", ["2027-01-13"]), ADMIN),
    ("pug_sg0_eqd_admin", f("project_start_gate_0", "=d", ["2027-01-13"]), ADMIN),
    ("pug_sg2_camel_eqd_admin", f("projectStartGate2", "=d", ["2027-01-13"]), ADMIN),
    ("pug_sg3_camel_eqd_admin", f("projectStartGate3", "=d", ["2027-02-24"]), ADMIN),
    ("pug_sg19_camel_eqd_admin", f("projectStartGate19", "=d", ["2027-01-13"]), ADMIN),
    ("pug_sg2_eqd_member", f("project_start_gate_2", "=d", ["2027-01-13"]), MEMBER),
    ("pug_sg2_eqd_share", f("project_start_gate_2", "=d", ["2027-01-13"]), SHARE),
    ("pug_sg2_eqd_outsider", f("project_start_gate_2", "=d", ["2027-01-13"]), OUTSIDER),
    ("pug_sg2_eqd_sort_name_desc_admin", f("project_start_gate_2", "=d", ["2027-01-13"]), ADMIN),
    ("pug_sg2_eqd_page2_admin", f("project_start_gate_2", "=d", ["2027-01-13"]), ADMIN),
    ("pug_sg2_eqd_combo_name_admin", [{"project_start_gate_2": {"operator": "=d", "values": ["2027-01-13"]}}, {"name": {"operator": "~", "values": ["Demo"]}}], ADMIN),
    ("pug_sg2_eqd_combo_bad_name_admin", [{"project_start_gate_2": {"operator": "=d", "values": ["2027-01-13"]}}, {"name": {"operator": "~", "values": ["zzz"]}}], ADMIN),
    ("pug_sg2_sg3_combo_admin", [{"project_start_gate_2": {"operator": "=d", "values": ["2027-01-13"]}}, {"project_start_gate_3": {"operator": "=d", "values": ["2027-02-24"]}}], ADMIN),
    ("pug_sg2_eqd_bad_sort_admin", f("project_start_gate_2", "=d", ["2027-01-13"]), ADMIN),
    ("pug_sg2_eqd_malformed_sort_admin", f("project_start_gate_2", "=d", ["2027-01-13"]), ADMIN),
]:
    if name == "pug_sg2_eqd_sort_name_desc_admin":
        addf(name, filters=filters, sort=[["name", "desc"]], headers=headers)
    elif name == "pug_sg2_eqd_page2_admin":
        addf(name, filters=filters, extra="pageSize=1&offset=2", headers=headers)
    elif name == "pug_sg2_eqd_bad_sort_admin":
        addf(name, filters=filters, sort=[["id", "asc"]], headers=headers)
    elif name == "pug_sg2_eqd_malformed_sort_admin":
        addf(name, filters=filters, raw_sort="abc", headers=headers)
    else:
        addf(name, filters=filters, headers=headers)

# userAction validation
for name, filters, headers in [
    ("pug_ua_bogus_eq_admin", f("userAction", "=", ["bogus"]), ADMIN),
    ("pug_ua_bogus_not_admin", f("userAction", "!", ["bogus"]), ADMIN),
    ("pug_ua_bogus_amp_admin", f("userAction", "&=", ["bogus"]), ADMIN),
    ("pug_ua_blank_eq_admin", f("userAction", "=", [""]), ADMIN),
    ("pug_ua_blank_not_admin", f("userAction", "!", [""]), ADMIN),
    ("pug_ua_blank_amp_admin", f("userAction", "&=", [""]), ADMIN),
    ("pug_ua_empty_eq_admin", f("userAction", "=", []), ADMIN),
    ("pug_ua_space_only_admin", f("userAction", "=", [" "]), ADMIN),
    ("pug_ua_star_admin", f("userAction", "*", [""]), ADMIN),
    ("pug_ua_none_admin", f("userAction", "!*", [""]), ADMIN),
    ("pug_ua_badop_tilde_known_admin", f("userAction", "~", ["work_packages/create"]), ADMIN),
    ("pug_ua_badop_tilde_bogus_admin", f("userAction", "~", ["bogus"]), ADMIN),
    ("pug_ua_badop_star_known_admin", f("userAction", "*", ["work_packages/create"]), ADMIN),
    ("pug_ua_dup_admin", f("userAction", "=", ["work_packages/create", "work_packages/create"]), ADMIN),
    ("pug_ua_mixed_unknown_admin", f("userAction", "=", ["work_packages/create", "bogus"]), ADMIN),
    ("pug_ua_case_sensitive_admin", f("userAction", "=", ["WORK_PACKAGES/CREATE"]), ADMIN),
    ("pug_ua_padded_admin", f("userAction", "=", [" work_packages/create "]), ADMIN),
    ("pug_ua_minus1_eq_admin", f("userAction", "=", ["-1"]), ADMIN),
    ("pug_ua_minus1_not_admin", f("userAction", "!", ["-1"]), ADMIN),
    ("pug_ua_minus1_amp_admin", f("userAction", "&=", ["-1"]), ADMIN),
    ("pug_ua_snake_admin", f("user_action", "=", ["work_packages/create"]), ADMIN),
]:
    addf(name, filters=filters, headers=headers)

# userAction real capabilities
for name, filters, headers in [
    ("pug_ua_wp_create_eq_admin", f("userAction", "=", ["work_packages/create"]), ADMIN),
    ("pug_ua_wp_create_amp_admin", f("userAction", "&=", ["work_packages/create"]), ADMIN),
    ("pug_ua_wp_create_not_admin", f("userAction", "!", ["work_packages/create"]), ADMIN),
    ("pug_ua_proj_update_eq_admin", f("userAction", "=", ["projects/update"]), ADMIN),
    ("pug_ua_proj_update_not_admin", f("userAction", "!", ["projects/update"]), ADMIN),
    ("pug_ua_proj_create_eq_admin", f("userAction", "=", ["projects/create"]), ADMIN),
    ("pug_ua_proj_create_not_admin", f("userAction", "!", ["projects/create"]), ADMIN),
    ("pug_ua_meetings_read_eq_admin", f("userAction", "=", ["meetings/read"]), ADMIN),
    ("pug_ua_time_read_eq_admin", f("userAction", "=", ["time_entries/read"]), ADMIN),
    ("pug_ua_memberships_create_eq_admin", f("userAction", "=", ["memberships/create"]), ADMIN),
    ("pug_ua_wp_read_eq_admin", f("userAction", "=", ["work_packages/read"]), ADMIN),
    ("pug_ua_two_eq_admin", f("userAction", "=", ["work_packages/create", "projects/update"]), ADMIN),
    ("pug_ua_two_amp_admin", f("userAction", "&=", ["work_packages/create", "projects/update"]), ADMIN),
    ("pug_ua_two_amp_conflict_admin", f("userAction", "&=", ["work_packages/create", "meetings/read"]), ADMIN),
    ("pug_ua_two_not_admin", f("userAction", "!", ["work_packages/create", "projects/update"]), ADMIN),
    ("pug_ua_mixed_blank_eq_admin", f("userAction", "=", ["", "work_packages/create"]), ADMIN),
    ("pug_ua_mixed_space_eq_admin", f("userAction", "=", [" ", "work_packages/create"]), ADMIN),
    ("pug_ua_empty_blank_amp_admin", f("userAction", "&=", ["", "work_packages/create"]), ADMIN),
    ("pug_ua_wp_create_eq_member", f("userAction", "=", ["work_packages/create"]), MEMBER),
    ("pug_ua_wp_create_amp_member", f("userAction", "&=", ["work_packages/create"]), MEMBER),
    ("pug_ua_wp_create_not_member", f("userAction", "!", ["work_packages/create"]), MEMBER),
    ("pug_ua_proj_update_eq_member", f("userAction", "=", ["projects/update"]), MEMBER),
    ("pug_ua_proj_update_not_member", f("userAction", "!", ["projects/update"]), MEMBER),
    ("pug_ua_memberships_create_eq_member", f("userAction", "=", ["memberships/create"]), MEMBER),
    ("pug_ua_memberships_create_not_member", f("userAction", "!", ["memberships/create"]), MEMBER),
    ("pug_ua_wp_create_eq_share", f("userAction", "=", ["work_packages/create"]), SHARE),
    ("pug_ua_wp_create_eq_outsider", f("userAction", "=", ["work_packages/create"]), OUTSIDER),
]:
    addf(name, filters=filters, headers=headers)

# userAction combined / paging / sorting / errors
for name, filters, sort, extra in [
    ("pug_ua_wp_create_sort_name_asc_admin", f("userAction", "=", ["work_packages/create"]), [["name", "asc"]], None),
    ("pug_ua_wp_create_sort_name_desc_admin", f("userAction", "=", ["work_packages/create"]), [["name", "desc"]], None),
    ("pug_ua_wp_create_page2_admin", f("userAction", "=", ["work_packages/create"]), None, "pageSize=2&offset=2"),
    ("pug_ua_proj_create_page2_admin", f("userAction", "=", ["projects/create"]), None, "pageSize=2&offset=1"),
    ("pug_ua_combo_name_admin", [{"userAction": {"operator": "=", "values": ["work_packages/create"]}}, {"name": {"operator": "~", "values": ["Demo"]}}], None, None),
    ("pug_ua_combo_active_admin", [{"userAction": {"operator": "=", "values": ["work_packages/create"]}}, {"active": {"operator": "=", "values": ["t"]}}], None, None),
    ("pug_ua_combo_gate_admin", [{"userAction": {"operator": "=", "values": ["work_packages/create"]}}, {"project_start_gate_2": {"operator": "=d", "values": ["2027-01-13"]}}], None, None),
    ("pug_ua_combo_gate_bad_ua_admin", [{"userAction": {"operator": "=", "values": ["bogus"]}}, {"project_start_gate_2": {"operator": "=d", "values": ["2027-01-13"]}}], None, None),
    ("pug_ua_bad_filter_bad_sort_admin", f("userAction", "=", ["bogus"]), [["id", "asc"]], None),
    ("pug_ua_bad_filter_malformed_sort_admin", f("userAction", "=", ["bogus"]), None, None),
]:
    if name == "pug_ua_bad_filter_malformed_sort_admin":
        addf(name, filters=filters, raw_sort="abc")
    else:
        addf(name, filters=filters, sort=sort, extra=extra)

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
manifest = {"base_url": BASE, "tag": "projects_user_action_phase_gates", "cases": []}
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
