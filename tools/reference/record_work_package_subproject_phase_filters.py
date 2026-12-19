import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

W1 = "/api/v3/workspaces/1/work_packages"
W3 = "/api/v3/workspaces/3/work_packages"
GLOBAL = "/api/v3/work_packages"
CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

for name, p, h in [
    ("wpf_sub_star_w1", W1 + "?filters=" + enc(f("subproject_id", "*", [])) + "&pageSize=2", ADMIN),
    ("wpf_sub_star_alias_w1", W1 + "?filters=" + enc(f("subprojectId", "*", [])) + "&pageSize=2", ADMIN),
    ("wpf_sub_none_w1", W1 + "?filters=" + enc(f("subproject_id", "!*", [])) + "&pageSize=2", ADMIN),
    ("wpf_sub_eq1_w1", W1 + "?filters=" + enc(f("subproject_id", "=", ["1"])) + "&pageSize=2", ADMIN),
    ("wpf_sub_eq2_w1", W1 + "?filters=" + enc(f("subproject_id", "=", ["2"])) + "&pageSize=2", ADMIN),
    ("wpf_sub_not2_w1", W1 + "?filters=" + enc(f("subproject_id", "!", ["2"])) + "&pageSize=2", ADMIN),
    ("wpf_sub_eq_blank_w1", W1 + "?filters=" + enc(f("subproject_id", "=", [""])) + "&pageSize=2", ADMIN),
    ("wpf_sub_eq_abc_w1", W1 + "?filters=" + enc(f("subproject_id", "=", ["abc"])) + "&pageSize=2", ADMIN),
    ("wpf_sub_badop_w1", W1 + "?filters=" + enc(f("subproject_id", "~", ["1"])) + "&pageSize=2", ADMIN),
    ("wpf_sub_dup_w1", W1 + "?filters=" + enc(f("subproject_id", "=", ["1", "1"])) + "&pageSize=2", ADMIN),
    ("wpf_sub_eq12_w1", W1 + "?filters=" + enc(f("subproject_id", "=", ["1", "2"])) + "&pageSize=2", ADMIN),
    ("wpf_sub_star_member_w3", W3 + "?filters=" + enc(f("subproject_id", "*", [])) + "&pageSize=2", MEMBER),
    ("wpf_sub_none_member_w3", W3 + "?filters=" + enc(f("subproject_id", "!*", [])) + "&pageSize=2", MEMBER),
    ("wpf_sub_eq3_member_w3", W3 + "?filters=" + enc(f("subproject_id", "=", ["3"])) + "&pageSize=2", MEMBER),
    ("wpf_sub_star_global", GLOBAL + "?filters=" + enc(f("subproject_id", "*", [])) + "&pageSize=2", ADMIN),
    ("wpf_sub_none_global", GLOBAL + "?filters=" + enc(f("subproject_id", "!*", [])) + "&pageSize=2", ADMIN),
    ("wpf_sub_eq1_global", GLOBAL + "?filters=" + enc(f("subproject_id", "=", ["1"])) + "&pageSize=2", ADMIN),
    ("wpf_sub_blank_global", GLOBAL + "?filters=" + enc(f("subproject_id", "=", [""])) + "&pageSize=2", ADMIN),
    ("wpf_only_star_w1", W1 + "?filters=" + enc(f("only_subproject_id", "*", [])) + "&pageSize=2", ADMIN),
    ("wpf_only_star2_w1", W1 + "?filters=" + enc(f("only_subproject_id", "!*", [])) + "&pageSize=2", ADMIN),
    ("wpf_only_eq1_w1", W1 + "?filters=" + enc(f("only_subproject_id", "=", ["1"])) + "&pageSize=2", ADMIN),
    ("wpf_only_not1_w1", W1 + "?filters=" + enc(f("only_subproject_id", "!", ["1"])) + "&pageSize=2", ADMIN),
    ("wpf_only_blank_w1", W1 + "?filters=" + enc(f("only_subproject_id", "=", [""])) + "&pageSize=2", ADMIN),
    ("wpf_only_abc_w1", W1 + "?filters=" + enc(f("only_subproject_id", "=", ["abc"])) + "&pageSize=2", ADMIN),
    ("wpf_only_badop_w1", W1 + "?filters=" + enc(f("only_subproject_id", "~", ["1"])) + "&pageSize=2", ADMIN),
    ("wpf_only_dup_w1", W1 + "?filters=" + enc(f("only_subproject_id", "=", ["1", "1"])) + "&pageSize=2", ADMIN),
    ("wpf_only_alias_w1", W1 + "?filters=" + enc(f("onlySubprojectId", "=", ["1"])) + "&pageSize=2", ADMIN),
    ("wpf_phase_eq1_global", GLOBAL + "?filters=" + enc(f("projectPhaseDefinition", "=", ["1"])) + "&pageSize=5", ADMIN),
    ("wpf_phase_eq2_global", GLOBAL + "?filters=" + enc(f("projectPhaseDefinition", "=", ["2"])) + "&pageSize=5", ADMIN),
    ("wpf_phase_eq12_global", GLOBAL + "?filters=" + enc(f("projectPhaseDefinition", "=", ["1", "2"])) + "&pageSize=5", ADMIN),
    ("wpf_phase_not2_global", GLOBAL + "?filters=" + enc(f("projectPhaseDefinition", "!", ["2"])) + "&pageSize=5", ADMIN),
    ("wpf_phase_any_global", GLOBAL + "?filters=" + enc(f("projectPhaseDefinition", "*", [])) + "&pageSize=5", ADMIN),
    ("wpf_phase_none_global", GLOBAL + "?filters=" + enc(f("projectPhaseDefinition", "!*", [])) + "&pageSize=5", ADMIN),
    ("wpf_phase_blank_global", GLOBAL + "?filters=" + enc(f("projectPhaseDefinition", "=", [""])) + "&pageSize=5", ADMIN),
    ("wpf_phase_abc_global", GLOBAL + "?filters=" + enc(f("projectPhaseDefinition", "=", ["abc"])) + "&pageSize=5", ADMIN),
    ("wpf_phase_badop_global", GLOBAL + "?filters=" + enc(f("projectPhaseDefinition", "~", ["1"])) + "&pageSize=5", ADMIN),
    ("wpf_phase_dup_global", GLOBAL + "?filters=" + enc(f("projectPhaseDefinition", "=", ["1", "1"])) + "&pageSize=5", ADMIN),
    ("wpf_phase_alias_global", GLOBAL + "?filters=" + enc(f("project_phase_definition_id", "=", ["1"])) + "&pageSize=5", ADMIN),
    ("wpf_phase_eq1_w1", W1 + "?filters=" + enc(f("projectPhaseDefinition", "=", ["1"])) + "&pageSize=5", ADMIN),
    ("wpf_phase_not2_w1", W1 + "?filters=" + enc(f("projectPhaseDefinition", "!", ["2"])) + "&pageSize=5", ADMIN),
    ("wpf_phase_any_w1", W1 + "?filters=" + enc(f("projectPhaseDefinition", "*", [])) + "&pageSize=5", ADMIN),
    ("wpf_phase_none_w1", W1 + "?filters=" + enc(f("projectPhaseDefinition", "!*", [])) + "&pageSize=5", ADMIN),
    ("wpf_phase_badop_w1", W1 + "?filters=" + enc(f("projectPhaseDefinition", "~", ["1"])) + "&pageSize=5", ADMIN),
    ("wpf_phase_eq1_member_w3", W3 + "?filters=" + enc(f("projectPhaseDefinition", "=", ["1"])) + "&pageSize=5", MEMBER),
    ("wpf_phase_any_member_w3", W3 + "?filters=" + enc(f("projectPhaseDefinition", "*", [])) + "&pageSize=5", MEMBER),
    ("wpf_phase_not2_member_w3", W3 + "?filters=" + enc(f("projectPhaseDefinition", "!", ["2"])) + "&pageSize=5", MEMBER),
    ("wpf_phase_eq1_status", W1 + "?filters=" + enc([{"projectPhaseDefinition": {"operator": "=", "values": ["1"]}}, {"status": {"operator": "o", "values": []}}]) + "&pageSize=2", ADMIN),
    ("wpf_sub_star_status", W1 + "?filters=" + enc([{"subproject_id": {"operator": "*", "values": []}}, {"status": {"operator": "o", "values": []}}]) + "&pageSize=2", ADMIN),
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
manifest = {"base_url": BASE, "tag": "work_package_subproject_phase_filters", "cases": []}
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
