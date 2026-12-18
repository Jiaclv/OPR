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

BASE_PATH = "/api/v3/capabilities"
CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

# base/auth/aliases
for name, p, h in [
    ("cap_no_filters_admin", BASE_PATH, ADMIN),
    ("cap_empty_filters_admin", BASE_PATH + "?filters=" + enc([]), ADMIN),
    ("cap_malformed_filters_admin", BASE_PATH + "?filters=abc", ADMIN),
    ("cap_anonymous", BASE_PATH, {}),
    ("cap_expired", BASE_PATH, EXPIRED),
    ("cap_anonymous_bad_filter", path(BASE_PATH, filters=f("bogus", "=", ["x"])), {}),
    ("cap_principal4_admin", path(BASE_PATH, filters=f("principalId", "=", ["4"])), ADMIN),
    ("cap_principal_alias_admin", path(BASE_PATH, filters=f("principal", "=", ["4"])), ADMIN),
    ("cap_principal_snake_admin", path(BASE_PATH, filters=f("principal_id", "=", ["4"])), ADMIN),
    ("cap_context_w1_admin", path(BASE_PATH, filters=f("context", "=", ["w1"])), ADMIN),
    ("cap_context_alias_admin", path(BASE_PATH, filters=f("contextId", "=", ["w1"])), ADMIN),
    ("cap_context_w_admin", path(BASE_PATH, filters=f("context", "=", ["w"])), ADMIN),
    ("cap_action_with_principal", path(BASE_PATH, filters=[{"principalId": {"operator": "=", "values": ["4"]}}, {"action": {"operator": "=", "values": ["work_packages/create"]}}]), ADMIN),
    ("cap_id_w1_4_admin", path(BASE_PATH, filters=f("id", "=", ["work_packages/create/w1-4"])), ADMIN),
    ("cap_id_g4_admin", path(BASE_PATH, filters=f("id", "=", ["work_packages/create/g-4"])), ADMIN),
    ("cap_principal4_context_w1_admin", path(BASE_PATH, filters=[{"principalId": {"operator": "=", "values": ["4"]}}, {"context": {"operator": "=", "values": ["w1"]}}]), ADMIN),
    ("cap_principal5_context_w3_admin", path(BASE_PATH, filters=[{"principalId": {"operator": "=", "values": ["5"]}}, {"context": {"operator": "=", "values": ["w3"]}}]), ADMIN),
    ("cap_member_principal5", path(BASE_PATH, filters=f("principalId", "=", ["5"])), MEMBER),
    ("cap_member_principal4", path(BASE_PATH, filters=f("principalId", "=", ["4"])), MEMBER),
    ("cap_member_context_w3", path(BASE_PATH, filters=f("context", "=", ["w3"])), MEMBER),
    ("cap_member_context_w1", path(BASE_PATH, filters=f("context", "=", ["w1"])), MEMBER),
    ("cap_member_no_filters", BASE_PATH, MEMBER),
    ("cap_outsider_principal7", path(BASE_PATH, filters=f("principalId", "=", ["7"])), OUTSIDER),
]:
    add(name, p, h)

# filter validation/operators
for name, filters in [
    ("cap_unknown_filter", f("bogus", "=", ["x"])),
    ("cap_unknown_and_valid", [{"bogus": {"operator": "=", "values": ["x"]}}, {"principalId": {"operator": "=", "values": ["4"]}}]),
    ("cap_principal_bad_value", f("principalId", "=", ["abc"])),
    ("cap_principal_blank", f("principalId", "=", [""])),
    ("cap_principal_empty", f("principalId", "=", [])),
    ("cap_principal_minus1", f("principalId", "=", ["-1"])),
    ("cap_principal_not4_with_ctx", [{"context": {"operator": "=", "values": ["w1"]}}, {"principalId": {"operator": "!", "values": ["4"]}}]),
    ("cap_principal_ge_with_ctx", [{"context": {"operator": "=", "values": ["w1"]}}, {"principalId": {"operator": ">=", "values": ["4"]}}]),
    ("cap_principal_le_with_ctx", [{"context": {"operator": "=", "values": ["w1"]}}, {"principalId": {"operator": "<=", "values": ["5"]}}]),
    ("cap_principal_star_with_ctx", [{"context": {"operator": "=", "values": ["w1"]}}, {"principalId": {"operator": "*", "values": [""]}}]),
    ("cap_principal_badop", f("principalId", "~", ["4"])),
    ("cap_context_invalid", f("context", "=", ["x1"])),
    ("cap_context_blank", f("context", "=", [""])),
    ("cap_context_empty", f("context", "=", [])),
    ("cap_context_g0", f("context", "=", ["g0"])),
    ("cap_context_p1", f("context", "=", ["p1"])),
    ("cap_context_w999", f("context", "=", ["w999"])),
    ("cap_context_multi", f("context", "=", ["w1", "w3"])),
    ("cap_context_mixed_bad", f("context", "=", ["w1", "x"])),
    ("cap_context_not_w1", f("context", "!", ["w1"])),
    ("cap_context_badop", f("context", "~", ["w1"])),
    ("cap_action_malformed", f("action", "=", ["bogus"])),
    ("cap_action_case", f("action", "=", ["WORK_PACKAGES/CREATE"])),
    ("cap_action_blank", f("action", "=", [""])),
    ("cap_action_not", [{"context": {"operator": "=", "values": ["w1"]}}, {"action": {"operator": "!", "values": ["work_packages/create"]}}]),
    ("cap_action_malformed_with_ctx", [{"context": {"operator": "=", "values": ["w1"]}}, {"action": {"operator": "=", "values": ["bogus"]}}]),
    ("cap_id_malformed", f("id", "=", ["bogus"])),
    ("cap_id_p1_4", f("id", "=", ["work_packages/create/p1-4"])),
    ("cap_id_bad_ctx", f("id", "=", ["work_packages/create/x1-4"])),
    ("cap_id_blank", f("id", "=", [""])),
    ("cap_id_not_w1_4", f("id", "!", ["work_packages/create/w1-4"])),
    ("cap_two_filter_errors", [{"context": {"operator": "=", "values": ["x"]}}, {"action": {"operator": "=", "values": ["bogus"]}}]),
    ("cap_two_bad_bad_sort", [{"context": {"operator": "=", "values": ["x"]}}, {"action": {"operator": "=", "values": ["bogus"]}}]),
]:
    if name == "cap_two_bad_bad_sort":
        add(name, path(BASE_PATH, filters=filters, sort=[["bogus", "asc"]]))
    else:
        add(name, path(BASE_PATH, filters=filters))

# sort
for name, sort, raw_sort in [
    ("cap_sort_id_asc", [["id", "asc"]], None),
    ("cap_sort_id_desc", [["id", "desc"]], None),
    ("cap_sort_id_bad_dir", [["id", "up"]], None),
    ("cap_sort_bogus", [["bogus", "asc"]], None),
    ("cap_sort_action", [["action", "asc"]], None),
    ("cap_sort_empty", [], None),
    ("cap_sort_object", None, '{"id":"asc"}'),
    ("cap_sort_malformed", None, "abc"),
]:
    add(name, path(BASE_PATH, filters=f("principalId", "=", ["4"]), sort=sort, raw_sort=raw_sort))

# pagination and select
for name, extra in [
    ("cap_page2_size2", "pageSize=2&offset=2"),
    ("cap_page1_size2", "pageSize=2&offset=1"),
    ("cap_page_size0", "pageSize=0&offset=1"),
    ("cap_offset_beyond", "pageSize=2&offset=99"),
    ("cap_page_size_neg1", "pageSize=-1&offset=1"),
    ("cap_select_total", "select=total"),
    ("cap_select_star", "select=*"),
    ("cap_select_elements_id", "select=elements/id"),
    ("cap_select_default_explicit", "select=*,elements/*"),
]:
    add(name, path(BASE_PATH, filters=f("principalId", "=", ["4"]), extra=extra))

# detail
for name, p, h in [
    ("cap_detail_w1_4_admin", BASE_PATH + "/work_packages%2Fcreate%2Fw1-4", ADMIN),
    ("cap_detail_w1_4_member", BASE_PATH + "/work_packages%2Fcreate%2Fw1-4", MEMBER),
    ("cap_detail_g4_admin", BASE_PATH + "/default_hourly_rates%2Fcreate%2Fg-4", ADMIN),
    ("cap_detail_bad_admin", BASE_PATH + "/bogus", ADMIN),
    ("cap_detail_anonymous", BASE_PATH + "/work_packages%2Fcreate%2Fw1-4", {}),
    ("cap_detail_expired", BASE_PATH + "/work_packages%2Fcreate%2Fw1-4", EXPIRED),
    ("cap_detail_raw_slash", BASE_PATH + "/work_packages/create/w1-4", ADMIN),
    ("cap_detail_other_member", BASE_PATH + "/boards%2Fcreate%2Fw1-4", MEMBER),
    ("cap_detail_contexts_global", BASE_PATH + "/contexts/global", ADMIN),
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
        with urllib.request.urlopen(req, timeout=120) as resp:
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
manifest = {"base_url": BASE, "tag": "capabilities", "cases": []}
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
