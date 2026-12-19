import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

def qv(value):
    return urllib.parse.quote(value, safe="")

QD = "/api/v3/queries/default"
WQD = "/api/v3/workspaces/1/queries/default"
Q3 = "/api/v3/queries/3"
LABELS_A = enc({"left": "Left label", "right": "Right label", "farRight": "Far right"})
LABELS_B = enc({"right": "R", "farRight": "F", "left": "L"})
LABELS_C = enc({"farRight": "F", "left": "L", "right": "R"})
LABELS_NUM = enc({"left": 1, "right": "R", "farRight": "F"})

CASES = [
    ("qdv_detail_display_table", Q3 + "?displayRepresentation=table"),
    ("qdv_detail_display_cards", Q3 + "?displayRepresentation=cards"),
    ("qdv_detail_display_bogus", Q3 + "?displayRepresentation=bogus"),
    ("qdv_detail_display_empty", Q3 + "?displayRepresentation="),
    ("qdv_detail_labels_a", Q3 + "?timelineLabels=" + LABELS_A),
    ("qdv_detail_labels_b", Q3 + "?timelineLabels=" + LABELS_B),
    ("qdv_detail_labels_c", Q3 + "?timelineLabels=" + LABELS_C),
    ("qdv_detail_labels_num", Q3 + "?timelineLabels=" + LABELS_NUM),
    ("qdv_detail_labels_empty_obj", Q3 + "?timelineLabels=" + enc({})),
    ("qdv_detail_labels_missing_key", Q3 + "?timelineLabels=" + enc({"left": "L"})),
    ("qdv_detail_labels_extra_key", Q3 + "?timelineLabels=" + enc({"left": "L", "right": "R", "farRight": "F", "extra": "X"})),
    ("qdv_detail_labels_blank_value", Q3 + "?timelineLabels="),
    ("qdv_detail_labels_abc", Q3 + "?timelineLabels=abc"),
    ("qdv_detail_labels_brace", Q3 + "?timelineLabels=" + qv("{")),
    ("qdv_detail_timestamps_now", Q3 + "?timestamps=now"),
    ("qdv_detail_timestamps_pt0s", Q3 + "?timestamps=PT0S"),
    ("qdv_detail_timestamps_empty", Q3 + "?timestamps="),
    ("qdv_detail_timestamps_dup", Q3 + "?timestamps=PT0S%2CPT0S"),
    ("qdv_detail_timestamps_abc", Q3 + "?timestamps=abc"),
    ("qdv_detail_timestamps_mixed", Q3 + "?timestamps=PT0S%2Cbad"),
    ("qdv_detail_zoom_bogus", Q3 + "?timelineZoomLevel=bogus"),
    ("qdv_detail_combo", Q3 + "?displayRepresentation=cards&timelineLabels=" + LABELS_B + "&timestamps=now&timelineVisible=true&timelineZoomLevel=months&highlightingMode=status&columns%5B%5D=id&columns%5B%5D=subject&pageSize=2"),
    ("qdv_detail_slash_display", Q3 + "/?displayRepresentation=table&timestamps=PT0S"),
    ("qdv_default_display_table", QD + "?displayRepresentation=table"),
    ("qdv_default_display_cards", QD + "?displayRepresentation=cards"),
    ("qdv_default_display_empty", QD + "?displayRepresentation="),
    ("qdv_default_labels_a", QD + "?timelineLabels=" + LABELS_A),
    ("qdv_default_labels_b", QD + "?timelineLabels=" + LABELS_B),
    ("qdv_default_labels_num", QD + "?timelineLabels=" + LABELS_NUM),
    ("qdv_default_labels_empty_obj", QD + "?timelineLabels=" + enc({})),
    ("qdv_default_labels_missing_key", QD + "?timelineLabels=" + enc({"left": "L"})),
    ("qdv_default_labels_extra_key", QD + "?timelineLabels=" + enc({"left": "L", "right": "R", "farRight": "F", "extra": "X"})),
    ("qdv_default_labels_blank_value", QD + "?timelineLabels="),
    ("qdv_default_labels_abc", QD + "?timelineLabels=abc"),
    ("qdv_default_timestamps_now", QD + "?timestamps=now"),
    ("qdv_default_timestamps_empty", QD + "?timestamps="),
    ("qdv_default_timestamps_dup", QD + "?timestamps=PT0S%2CPT0S"),
    ("qdv_default_timestamps_abc", QD + "?timestamps=abc"),
    ("qdv_default_zoom_bogus", QD + "?timelineZoomLevel=bogus"),
    ("qdv_default_combo", QD + "?displayRepresentation=table&timelineLabels=" + LABELS_C + "&timestamps=now&timelineVisible=true&timelineZoomLevel=months&highlightingMode=status&groupBy=status&pageSize=2"),
    ("qdv_workspace_combo", WQD + "?displayRepresentation=cards&timelineLabels=" + LABELS_A + "&timestamps=PT0S%2CPT0S&timelineZoomLevel=weeks&groupBy=status&pageSize=2"),
    ("qdv_project_alias_display", "/api/v3/projects/1/queries/default?displayRepresentation=table&timelineLabels=" + LABELS_B),
    ("qdv_workspace_labels_invalid", WQD + "?timelineLabels=" + enc({"left": "L"})),
]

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
manifest = {"base_url": BASE, "tag": "query_display_timeline", "cases": []}
with ThreadPoolExecutor(max_workers=4) as executor:
    results = list(executor.map(lambda item: call(item[1], ADMIN), CASES))
for (name, path_value), rec in zip(CASES, results):
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rec, fh, ensure_ascii=False, indent=2); fh.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as fh:
    json.dump(manifest, fh, ensure_ascii=False, indent=2); fh.write("\n")
print("cases:", len(manifest["cases"]))
