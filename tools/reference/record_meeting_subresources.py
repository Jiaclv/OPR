import hashlib, json, os, sys, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
SESSIONS = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

def session_cookie(name):
    return {"Cookie": "_open_project_session=" + SESSIONS[name]["cookie"]}

ADMIN = bearer("ref_auth_admin")
MEMBER = bearer("ref_auth_member")
OUTSIDER = bearer("ref_auth_outsider")
SHARE = bearer("ref_auth_share")
INVALID = {"Authorization": "Bearer opapi-invalid"}

CASES = [
    # global agenda items
    ("meeting_agenda_item1_admin", "/api/v3/meeting_agenda_items/1", ADMIN),
    ("meeting_agenda_item3_admin", "/api/v3/meeting_agenda_items/3", ADMIN),
    ("meeting_agenda_item7_admin", "/api/v3/meeting_agenda_items/7", ADMIN),
    ("meeting_agenda_item36_admin", "/api/v3/meeting_agenda_items/36", ADMIN),
    ("meeting_agenda_item1_member", "/api/v3/meeting_agenda_items/1", MEMBER),
    ("meeting_agenda_item1_outsider", "/api/v3/meeting_agenda_items/1", OUTSIDER),
    ("meeting_agenda_item1_share", "/api/v3/meeting_agenda_items/1", SHARE),
    ("meeting_agenda_item1_anonymous", "/api/v3/meeting_agenda_items/1", None),
    ("meeting_agenda_item1_invalid_token", "/api/v3/meeting_agenda_items/1", INVALID),
    ("meeting_agenda_item1_session_member", "/api/v3/meeting_agenda_items/1", session_cookie("valid_member")),
    ("meeting_agenda_item1_session_expired", "/api/v3/meeting_agenda_items/1", session_cookie("expired_member")),
    ("meeting_agenda_item999_admin", "/api/v3/meeting_agenda_items/999", ADMIN),
    ("meeting_agenda_item_abc_admin", "/api/v3/meeting_agenda_items/abc", ADMIN),
    # nested agenda items list
    ("meeting1_agenda_items_admin", "/api/v3/meetings/1/agenda_items", ADMIN),
    ("meeting2_agenda_items_admin", "/api/v3/meetings/2/agenda_items", ADMIN),
    ("meeting6_agenda_items_admin", "/api/v3/meetings/6/agenda_items", ADMIN),
    ("meeting2_agenda_items_member", "/api/v3/meetings/2/agenda_items", MEMBER),
    ("meeting2_agenda_items_outsider", "/api/v3/meetings/2/agenda_items", OUTSIDER),
    ("meeting2_agenda_items_share", "/api/v3/meetings/2/agenda_items", SHARE),
    ("meeting2_agenda_items_anonymous", "/api/v3/meetings/2/agenda_items", None),
    ("meeting2_agenda_items_invalid_token", "/api/v3/meetings/2/agenda_items", INVALID),
    ("meeting2_agenda_items_session_expired", "/api/v3/meetings/2/agenda_items", session_cookie("expired_member")),
    ("meeting999_agenda_items_admin", "/api/v3/meetings/999/agenda_items", ADMIN),
    ("meeting_abc_agenda_items_admin", "/api/v3/meetings/abc/agenda_items", ADMIN),
    # nested single agenda item
    ("meeting2_agenda_item9_admin", "/api/v3/meetings/2/agenda_items/9", ADMIN),
    ("meeting2_agenda_item1_admin", "/api/v3/meetings/2/agenda_items/1", ADMIN),
    ("meeting1_agenda_item3_admin", "/api/v3/meetings/1/agenda_items/3", ADMIN),
    ("meeting2_agenda_item9_member", "/api/v3/meetings/2/agenda_items/9", MEMBER),
    ("meeting2_agenda_item9_outsider", "/api/v3/meetings/2/agenda_items/9", OUTSIDER),
    ("meeting2_agenda_item9_anonymous", "/api/v3/meetings/2/agenda_items/9", None),
    ("meeting2_agenda_item999_admin", "/api/v3/meetings/2/agenda_items/999", ADMIN),
    ("meeting2_agenda_item_abc_admin", "/api/v3/meetings/2/agenda_items/abc", ADMIN),
    # outcomes nested
    ("meeting2_agenda_item9_outcomes_admin", "/api/v3/meetings/2/agenda_items/9/outcomes", ADMIN),
    ("meeting1_agenda_item1_outcomes_admin", "/api/v3/meetings/1/agenda_items/1/outcomes", ADMIN),
    ("meeting2_agenda_item9_outcomes_member", "/api/v3/meetings/2/agenda_items/9/outcomes", MEMBER),
    ("meeting2_agenda_item9_outcomes_outsider", "/api/v3/meetings/2/agenda_items/9/outcomes", OUTSIDER),
    ("meeting2_agenda_item9_outcomes_anonymous", "/api/v3/meetings/2/agenda_items/9/outcomes", None),
    ("meeting2_agenda_item9_outcome1_admin", "/api/v3/meetings/2/agenda_items/9/outcomes/1", ADMIN),
    ("meeting2_agenda_item999_outcomes_admin", "/api/v3/meetings/2/agenda_items/999/outcomes", ADMIN),
    # global outcomes
    ("meeting_outcome1_admin", "/api/v3/meeting_outcomes/1", ADMIN),
    ("meeting_outcome1_member", "/api/v3/meeting_outcomes/1", MEMBER),
    ("meeting_outcome1_anonymous", "/api/v3/meeting_outcomes/1", None),
    ("meeting_outcome_abc_admin", "/api/v3/meeting_outcomes/abc", ADMIN),
    # sections nested list
    ("meeting1_sections_admin", "/api/v3/meetings/1/sections", ADMIN),
    ("meeting2_sections_admin", "/api/v3/meetings/2/sections", ADMIN),
    ("meeting6_sections_admin", "/api/v3/meetings/6/sections", ADMIN),
    ("meeting2_sections_member", "/api/v3/meetings/2/sections", MEMBER),
    ("meeting2_sections_outsider", "/api/v3/meetings/2/sections", OUTSIDER),
    ("meeting2_sections_share", "/api/v3/meetings/2/sections", SHARE),
    ("meeting2_sections_anonymous", "/api/v3/meetings/2/sections", None),
    ("meeting2_sections_invalid_token", "/api/v3/meetings/2/sections", INVALID),
    ("meeting999_sections_admin", "/api/v3/meetings/999/sections", ADMIN),
    # nested single section
    ("meeting1_section1_admin", "/api/v3/meetings/1/sections/1", ADMIN),
    ("meeting1_section2_admin", "/api/v3/meetings/1/sections/2", ADMIN),
    ("meeting2_section4_admin", "/api/v3/meetings/2/sections/4", ADMIN),
    ("meeting2_section3_admin", "/api/v3/meetings/2/sections/3", ADMIN),
    ("meeting2_section1_admin", "/api/v3/meetings/2/sections/1", ADMIN),
    ("meeting1_section2_member", "/api/v3/meetings/1/sections/2", MEMBER),
    ("meeting1_section2_anonymous", "/api/v3/meetings/1/sections/2", None),
    ("meeting1_section999_admin", "/api/v3/meetings/1/sections/999", ADMIN),
    ("meeting1_section_abc_admin", "/api/v3/meetings/1/sections/abc", ADMIN),
    # global sections
    ("meeting_section1_admin", "/api/v3/meeting_sections/1", ADMIN),
    ("meeting_section4_admin", "/api/v3/meeting_sections/4", ADMIN),
    ("meeting_section1_member", "/api/v3/meeting_sections/1", MEMBER),
    ("meeting_section1_outsider", "/api/v3/meeting_sections/1", OUTSIDER),
    ("meeting_section1_anonymous", "/api/v3/meeting_sections/1", None),
    ("meeting_section1_invalid_token", "/api/v3/meeting_sections/1", INVALID),
    ("meeting_section999_admin", "/api/v3/meeting_sections/999", ADMIN),
    ("meeting_section_abc_admin", "/api/v3/meeting_sections/abc", ADMIN),
    # attachments
    ("meeting1_attachments_admin", "/api/v3/meetings/1/attachments", ADMIN),
    ("meeting2_attachments_admin", "/api/v3/meetings/2/attachments", ADMIN),
    ("meeting2_attachments_member", "/api/v3/meetings/2/attachments", MEMBER),
    ("meeting2_attachments_outsider", "/api/v3/meetings/2/attachments", OUTSIDER),
    ("meeting2_attachments_anonymous", "/api/v3/meetings/2/attachments", None),
    # work package nested
    ("wp2_meeting_agenda_items_admin", "/api/v3/work_packages/2/meeting_agenda_items", ADMIN),
    ("wp2_meeting_agenda_items_member", "/api/v3/work_packages/2/meeting_agenda_items", MEMBER),
    ("wp2_meeting_agenda_items_outsider", "/api/v3/work_packages/2/meeting_agenda_items", OUTSIDER),
    ("wp2_meeting_agenda_items_share", "/api/v3/work_packages/2/meeting_agenda_items", SHARE),
    ("wp2_meeting_agenda_items_anonymous", "/api/v3/work_packages/2/meeting_agenda_items", None),
    ("wp7_meeting_agenda_items_admin", "/api/v3/work_packages/7/meeting_agenda_items", ADMIN),
    ("wp999_meeting_agenda_items_admin", "/api/v3/work_packages/999/meeting_agenda_items", ADMIN),
]

def call(path, headers):
    req = urllib.request.Request(BASE + path, method="GET")
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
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
manifest = {"base_url": BASE, "tag": "meeting_subresources", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
