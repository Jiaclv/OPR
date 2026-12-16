
import http.cookiejar, json, os, re, subprocess, urllib.parse, urllib.request, urllib.error
ROOT = r'D:\电力\天网赛博坦\openproject-rs'
class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl): return None
jar = http.cookiejar.CookieJar()
opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar))
html = opener.open('http://localhost:18082/login', timeout=20).read().decode('utf-8','replace')
csrf = re.findall(r'name="authenticity_token" value="([^"]+)"', html)[0]
data = urllib.parse.urlencode({'authenticity_token': csrf, 'username': 'ref_member', 'password': 'RefPass_member_2026!', 'login': 'Sign in'}).encode()
no_redirect = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar), NoRedirect())
try:
    resp = no_redirect.open(urllib.request.Request('http://localhost:18082/login', data=data, method='POST'), timeout=20)
    status, headers = resp.status, resp.headers
except urllib.error.HTTPError as e:
    status, headers = e.code, e.headers
print('rust_login_status', status, 'location', headers.get('Location'))
session_cookie = [c for c in jar if c.name == '_open_project_session'][0].value
# Rust API with Rust-created session
req = urllib.request.Request('http://localhost:18082/api/v3/statuses', headers={'Cookie': '_open_project_session=' + session_cookie})
with urllib.request.urlopen(req, timeout=20) as resp:
    rust_api_status, rust_body = resp.status, resp.read().decode('utf-8')
print('rust_api', rust_api_status, 'len', len(rust_body))
# Fetch session row created by Rust
psql = ['docker','exec','opref-db-1','psql','-U','postgres','-d','oprs_fixture_login','-tA','-F','|','-c',
        "select session_id, data, coalesce(user_id::text,'') from sessions where user_id=5 order by id desc limit 1"]
out = subprocess.run(psql, capture_output=True, text=True, encoding='utf-8').stdout.strip()
sid, data_b64, uid = out.split('|')
print('rust_session_row', sid[:10], 'data_len', len(data_b64), 'uid', uid)
# Insert the Rust-created session row into reference DB and ask Rails to authenticate with it
sql = "INSERT INTO sessions (session_id, data, user_id, updated_at) VALUES ('" + sid.replace("'", "''") + "', '" + data_b64.replace("'", "''") + "', " + uid + ", now());"
r = subprocess.run(['docker','exec','opref-db-1','psql','-U','postgres','-d','openproject','-v','ON_ERROR_STOP=1','-c',sql], capture_output=True, text=True, encoding='utf-8')
print('insert_ref_session_exit', r.returncode)
req = urllib.request.Request('http://localhost:18081/api/v3/statuses', headers={'Cookie': '_open_project_session=' + session_cookie})
try:
    with urllib.request.urlopen(req, timeout=20) as resp:
        rails_status, rails_body = resp.status, resp.read().decode('utf-8')
except urllib.error.HTTPError as e:
    rails_status, rails_body = e.code, e.read().decode('utf-8')
print('rails_api_with_rust_session', rails_status, 'body_matches_rust', rails_body == rust_body, 'len', len(rails_body))
# Cleanup reference session row and Rust session via logout
subprocess.run(['docker','exec','opref-db-1','psql','-U','postgres','-d','openproject','-c',"DELETE FROM sessions WHERE session_id='" + sid.replace("'", "''") + "';"], capture_output=True, text=True)
try:
    opener.open(urllib.request.Request('http://localhost:18082/logout', headers={'Cookie': '_open_project_session=' + session_cookie}), timeout=20).read()
except Exception:
    pass
result = {'rust_login_status': status, 'rust_login_location': headers.get('Location'), 'rust_api_status': rust_api_status,
          'rails_api_status_with_rust_session': rails_status, 'body_matches': rails_body == rust_body,
          'session_cookie_len': len(session_cookie), 'rust_session_id_prefix': sid[:10], 'rust_session_data_length': len(data_b64)}
with open(os.path.join(ROOT, 'evidence', 'T03', 'rails-reads-rust-session.json'), 'w', encoding='utf-8', newline='\n') as f:
    json.dump(result, f, ensure_ascii=False, indent=2); f.write('\n')
print(json.dumps(result, ensure_ascii=False))
