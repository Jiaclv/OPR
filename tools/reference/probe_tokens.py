
import json, base64, urllib.request, urllib.error
tokens = json.load(open(r'D:\电力\天网赛博坦\openproject-rs\deploy\reference\.fixture-tokens.json', encoding='utf-8'))
for name, tok in tokens.items():
    req = urllib.request.Request('http://localhost:18081/api/v3/statuses')
    req.add_header('Authorization', 'Basic ' + base64.b64encode(('apikey:'+tok).encode()).decode())
    try:
        with urllib.request.urlopen(req) as resp:
            body = resp.read().decode()
            print(name, len(tok), resp.status, body[:100])
    except urllib.error.HTTPError as e:
        print(name, len(tok), e.code, e.read().decode()[:160])
