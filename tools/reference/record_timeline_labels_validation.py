import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}

def q(raw):
    return urllib.parse.quote(raw, safe="")

def enc(value):
    return q(json.dumps(value, separators=(",", ":")))

W = "/api/v3/work_packages"
W1 = "/api/v3/workspaces/1/work_packages"
Q3 = "/api/v3/queries/3"
D = "/api/v3/queries/default"
CASES = []
def add(name, path, headers=ADMIN):
    CASES.append((name, path, headers))

add("tlv_w_valid_all", W + "?pageSize=2&timelineLabels=" + enc({"left":"Start","right":"End","farRight":"Far"}))
add("tlv_w_valid_reordered", W + "?pageSize=2&timelineLabels=" + q('{"farRight":"Far","left":"Start","right":"End"}'))
add("tlv_w_valid_numeric", W + "?pageSize=2&timelineLabels=" + enc({"left":1,"right":2,"farRight":3}))
add("tlv_w_valid_null_values", W + "?pageSize=2&timelineLabels=" + enc({"left":None,"right":None,"farRight":None}))
add("tlv_w_valid_nested", W + "?pageSize=2&timelineLabels=" + enc({"left":{"a":1},"right":["x"],"farRight":True}))
add("tlv_w_valid_empty_strings", W + "?pageSize=2&timelineLabels=" + enc({"left":"","right":"","farRight":""}))
add("tlv_w_valid_duplicate_left", W + "?pageSize=2&timelineLabels=" + q('{"left":"a","left":"b","right":"c","farRight":"d"}'))
add("tlv_w_blank_empty_obj", W + "?pageSize=2&timelineLabels=" + enc({}))
add("tlv_w_blank_empty_string_json", W + "?pageSize=2&timelineLabels=" + q('""'))
add("tlv_w_blank_empty_array", W + "?pageSize=2&timelineLabels=" + enc([]))
add("tlv_w_blank_null", W + "?pageSize=2&timelineLabels=" + q('null'))
add("tlv_w_invalid_missing_right", W + "?pageSize=2&timelineLabels=" + enc({"left":"Start","right":"End"}))
add("tlv_w_invalid_extra_key", W + "?pageSize=2&timelineLabels=" + enc({"left":"Start","right":"End","farRight":"Far","extra":"X"}))
add("tlv_w_invalid_unknown_only", W + "?pageSize=2&timelineLabels=" + enc({"foo":"x"}))
add("tlv_w_invalid_left_only", W + "?pageSize=2&timelineLabels=" + enc({"left":1}))
add("tlv_w_invalid_missing_valid_subset", W + "?pageSize=2&valid_subset=true&timelineLabels=" + enc({"left":"Start","right":"End"}))
add("tlv_w_bad_empty_value", W + "?pageSize=2&timelineLabels=")
add("tlv_w_bad_space", W + "?pageSize=2&timelineLabels=" + q(" "))
add("tlv_w_bad_notjson", W + "?pageSize=2&timelineLabels=" + q("notjson"))
add("tlv_w_bad_abc", W + "?pageSize=2&timelineLabels=" + q("abc"))
add("tlv_w_bad_open_brace", W + "?pageSize=2&timelineLabels=" + q("{"))
add("tlv_w_bad_missing_value", W + "?pageSize=2&timelineLabels=" + q('{"left":}'))
add("tlv_w_bad_trailing_comma", W + "?pageSize=2&timelineLabels=" + q('{"left":"a",}'))
add("tlv_w_json_string_x", W + "?pageSize=2&timelineLabels=" + q('"x"'))
add("tlv_w_json_string_space", W + "?pageSize=2&timelineLabels=" + q('" "'))
add("tlv_w_json_array", W + "?pageSize=2&timelineLabels=" + enc([1]))
add("tlv_w_json_number", W + "?pageSize=2&timelineLabels=" + q("1"))
add("tlv_w_json_zero", W + "?pageSize=2&timelineLabels=" + q("0"))
add("tlv_w_json_true", W + "?pageSize=2&timelineLabels=" + q("true"))
add("tlv_w_json_false", W + "?pageSize=2&timelineLabels=" + q("false"))
SORT = enc([["priority", "desc"]])
add("tlv_w_valid_group_sort", W + "?pageSize=5&groupBy=status&sortBy=" + SORT + "&timelineLabels=" + enc({"left":"L","right":"R","farRight":"F"}))
add("tlv_w_invalid_missing_group_sort", W + "?pageSize=5&groupBy=status&sortBy=" + SORT + "&timelineLabels=" + enc({"left":"L","right":"R"}))
add("tlv_w1_valid_all", W1 + "?pageSize=5&timelineLabels=" + enc({"left":"Start","right":"End","farRight":"Far"}))
add("tlv_w1_invalid_missing_right", W1 + "?pageSize=5&timelineLabels=" + enc({"left":"Start","right":"End"}))
add("tlv_w1_json_array", W1 + "?pageSize=5&timelineLabels=" + enc([1]))
add("tlv_w1_bad_notjson", W1 + "?pageSize=5&timelineLabels=" + q("notjson"))

add("tlv_q3_blank_null", Q3 + "?pageSize=1&timelineLabels=" + q("null"))
add("tlv_q3_blank_empty_string_json", Q3 + "?pageSize=1&timelineLabels=" + q('""'))
add("tlv_q3_blank_empty_array", Q3 + "?pageSize=1&timelineLabels=" + enc([]))
add("tlv_q3_valid_all", Q3 + "?pageSize=1&timelineLabels=" + enc({"left":"Start","right":"End","farRight":"Far"}))
add("tlv_q3_valid_duplicate_left", Q3 + "?pageSize=1&timelineLabels=" + q('{"left":"a","left":"b","right":"c","farRight":"d"}'))
add("tlv_q3_json_string_x", Q3 + "?pageSize=1&timelineLabels=" + q('"x"'))
add("tlv_q3_json_array", Q3 + "?pageSize=1&timelineLabels=" + enc([1]))
add("tlv_q3_json_number", Q3 + "?pageSize=1&timelineLabels=" + q("1"))
add("tlv_q3_json_zero", Q3 + "?pageSize=1&timelineLabels=" + q("0"))
add("tlv_q3_json_true", Q3 + "?pageSize=1&timelineLabels=" + q("true"))
add("tlv_q3_json_false", Q3 + "?pageSize=1&timelineLabels=" + q("false"))
add("tlv_q3_bad_space", Q3 + "?pageSize=1&timelineLabels=" + q(" "))
add("tlv_q3_bad_notjson", Q3 + "?pageSize=1&timelineLabels=" + q("notjson"))
add("tlv_q3_bad_missing_value", Q3 + "?pageSize=1&timelineLabels=" + q('{"left":}'))

add("tlv_def_blank_null", D + "?pageSize=1&timelineLabels=" + q("null"))
add("tlv_def_blank_empty_array", D + "?pageSize=1&timelineLabels=" + enc([]))
add("tlv_def_valid_all", D + "?pageSize=1&timelineLabels=" + enc({"left":"Start","right":"End","farRight":"Far"}))
add("tlv_def_valid_duplicate_left", D + "?pageSize=1&timelineLabels=" + q('{"left":"a","left":"b","right":"c","farRight":"d"}'))
add("tlv_def_json_string_x", D + "?pageSize=1&timelineLabels=" + q('"x"'))
add("tlv_def_json_array", D + "?pageSize=1&timelineLabels=" + enc([1]))
add("tlv_def_json_number", D + "?pageSize=1&timelineLabels=" + q("1"))
add("tlv_def_json_false", D + "?pageSize=1&timelineLabels=" + q("false"))
add("tlv_def_bad_notjson", D + "?pageSize=1&timelineLabels=" + q("notjson"))
add("tlv_def_bad_space", D + "?pageSize=1&timelineLabels=" + q(" "))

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
manifest = {"base_url": BASE, "tag": "timeline_labels_validation", "cases": []}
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
