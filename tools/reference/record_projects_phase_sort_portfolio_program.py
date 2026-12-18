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
    ("proj_f_portfolio_eq_1_admin", path(f("portfolio", "=", ["1"])), ADMIN),
    ("proj_f_portfolio_eq_999_admin", path(f("portfolio", "=", ["999"])), ADMIN),
    ("proj_f_portfolio_invalid_abc_admin", path(f("portfolio", "=", ["abc"])), ADMIN),
    ("proj_f_portfolio_blank_admin", path(f("portfolio", "=", [""])), ADMIN),
    ("proj_f_portfolio_not_1_admin", path(f("portfolio", "!", ["1"])), ADMIN),
    ("proj_f_portfolio_not_999_admin", path(f("portfolio", "!", ["999"])), ADMIN),
    ("proj_f_portfolio_any_admin", path(f("portfolio", "*", [""])), ADMIN),
    ("proj_f_portfolio_none_admin", path(f("portfolio", "!*", [""])), ADMIN),
    ("proj_f_portfolio_dup_admin", path(f("portfolio", "=", ["1", "1"])), ADMIN),
    ("proj_f_portfolio_multi_admin", path(f("portfolio", "=", ["1", "2"])), ADMIN),
    ("proj_f_portfolio_bad_op_tilde_admin", path(f("portfolio", "~", ["1"])), ADMIN),
    ("proj_f_portfolio_minus1_admin", path(f("portfolio", "=", ["-1"])), ADMIN),
    ("proj_f_portfolio_eq_1_member", path(f("portfolio", "=", ["1"])), MEMBER),
    ("proj_f_portfolio_none_member", path(f("portfolio", "!*", [""])), MEMBER),
    ("proj_f_program_eq_1_admin", path(f("program", "=", ["1"])), ADMIN),
    ("proj_f_program_eq_999_admin", path(f("program", "=", ["999"])), ADMIN),
    ("proj_f_program_invalid_abc_admin", path(f("program", "=", ["abc"])), ADMIN),
    ("proj_f_program_blank_admin", path(f("program", "=", [""])), ADMIN),
    ("proj_f_program_not_1_admin", path(f("program", "!", ["1"])), ADMIN),
    ("proj_f_program_not_999_admin", path(f("program", "!", ["999"])), ADMIN),
    ("proj_f_program_any_admin", path(f("program", "*", [""])), ADMIN),
    ("proj_f_program_none_admin", path(f("program", "!*", [""])), ADMIN),
    ("proj_f_program_bad_op_tilde_admin", path(f("program", "~", ["1"])), ADMIN),
    ("proj_f_program_minus1_admin", path(f("program", "=", ["-1"])), ADMIN),
    ("proj_f_program_none_member", path(f("program", "!*", [""])), MEMBER),
    ("proj_s_phase1_asc_admin", path(sort=[["projectPhase1", "asc"]]), ADMIN),
    ("proj_s_phase1_desc_admin", path(sort=[["projectPhase1", "desc"]]), ADMIN),
    ("proj_s_phase1_snake_asc_admin", path(sort=[["project_phase_1", "asc"]]), ADMIN),
    ("proj_s_phase2_asc_admin", path(sort=[["projectPhase2", "asc"]]), ADMIN),
    ("proj_s_phase4_asc_admin", path(sort=[["projectPhase4", "asc"]]), ADMIN),
    ("proj_s_phase1_asc_filter_member_of_f_admin", path(f("memberOf", "=", ["f"]), sort=[["projectPhase1", "asc"]]), ADMIN),
    ("proj_s_phase1_asc_name_desc_admin", path(sort=[["projectPhase1", "asc"], ["name", "desc"]]), ADMIN),
    ("proj_s_phase1_asc_member_admin", path(sort=[["projectPhase1", "asc"]]), MEMBER),
    ("proj_s_phase1_desc_filter_type_7_admin", path(f("type", "=", ["7"]), sort=[["projectPhase1", "desc"]]), ADMIN),
    ("proj_s_phase1_bad_dir_up_admin", path(sort=[["projectPhase1", "up"]]), ADMIN),
    ("proj_s_phase999_admin", path(sort=[["projectPhase999", "asc"]]), ADMIN),
    ("proj_s_phase0_admin", path(sort=[["projectPhase0", "asc"]]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "projects_phase_sort_portfolio_program", "cases": []}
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
