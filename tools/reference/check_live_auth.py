
import json, os, sys, urllib.request, urllib.error

base = sys.argv[1].rstrip('/')
ref_dir = sys.argv[2]
out_path = sys.argv[3] if len(sys.argv) > 3 else None
manifest = json.load(open(os.path.join(ref_dir, 'manifest.json'), encoding='utf-8'))
failures = []
checked = 0
for entry in manifest['cases']:
    name = entry['case']
    case = json.load(open(os.path.join(ref_dir, name + '.json'), encoding='utf-8'))
    req = urllib.request.Request(base + case['path'], method=case['method'])
    for k, v in case.get('extra_headers', {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=15) as resp:
            status, hdrs, raw = resp.status, resp.headers, resp.read().decode('utf-8')
    except urllib.error.HTTPError as e:
        status, hdrs, raw = e.code, e.headers, e.read().decode('utf-8')
    if status != case['status']:
        failures.append(f'{name}: status {status} != {case["status"]}')
    if raw != case['raw_body']:
        failures.append(f'{name}: body mismatch')
    for key, expected in case['headers'].items():
        if key == 'csp_present':
            actual = 'yes' if hdrs.get('content-security-policy') else 'no'
            if actual != expected:
                failures.append(f'{name}: csp_present {actual} != {expected}')
            continue
        actual = hdrs.get(key)
        if actual != expected:
            failures.append(f'{name}: header {key} {actual!r} != {expected!r}')
    checked += 1
result = {'record_dir': os.path.basename(ref_dir), 'base_url': base, 'checked': checked, 'failures': failures}
if out_path:
    with open(out_path, 'w', encoding='utf-8', newline='\n') as f:
        json.dump(result, f, ensure_ascii=False, indent=2); f.write('\n')
print(json.dumps(result, ensure_ascii=False, indent=2))
sys.exit(1 if failures else 0)
