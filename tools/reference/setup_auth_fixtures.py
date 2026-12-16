
import hashlib, hmac, json, os, subprocess
root = r'D:\电力\天网赛博坦\openproject-rs'
def psql(sql):
    out = subprocess.run(['docker','exec','opref-db-1','psql','-U','postgres','-d','openproject','-tAc',sql], capture_output=True, text=True, encoding='utf-8')
    if out.returncode != 0:
        raise SystemExit(out.stderr)
    return out.stdout.strip()
pepper = psql("select value from settings where name='hashed_token_pepper'")
tok_file = os.path.join(root, 'deploy', 'reference', '.prefix-tokens.json')
admin_plain = json.load(open(tok_file, encoding='utf-8'))['admin']
expected = psql(f"select value from tokens where user_id=4 and value='{hmac.new(pepper.encode(), admin_plain.encode(), hashlib.sha256).hexdigest()}'")
print('pepper_len', len(pepper), 'hmac_verified', bool(expected))
TOKENS = {
 'ref_auth_admin': 'opapi-t03-admin-7f3a9c2e1b4d',
 'ref_auth_member': 'opapi-t03-member-7f3a9c2e1b4d',
 'ref_auth_share': 'opapi-t03-share-7f3a9c2e1b4d',
 'ref_auth_outsider': 'opapi-t03-outsider-7f3a9c2e1b4d',
 'ref_auth_locked': 'opapi-t03-locked-7f3a9c2e1b4d',
 'ref_auth_expired': 'opapi-t03-expired-7f3a9c2e1b4d',
 'ref_auth_deleted': 'opapi-t03-deleted-7f3a9c2e1b4d',
 'ref_auth_revoke': 'opapi-t03-revoke-7f3a9c2e1b4d',
 'ref_auth_revoke_pre': 'opapi-t03-revokepre-7f3a9c2e1b4d',
 'ref_auth_unshare': 'opapi-t03-unshare-7f3a9c2e1b4d',
 'ref_auth_unshare_pre': 'opapi-t03-unsharepre-7f3a9c2e1b4d',
}
def modern(tok):
    return hmac.new(pepper.encode(), tok.encode(), hashlib.sha256).hexdigest()
lines = []
# existing users: add deterministic tokens
for login, token in [
    ('admin', TOKENS['ref_auth_admin']),
    ('ref_member', TOKENS['ref_auth_member']),
    ('ref_share', TOKENS['ref_auth_share']),
    ('ref_outsider', TOKENS['ref_auth_outsider']),
]:
    lines.append(f"INSERT INTO tokens (user_id, type, value, created_at) SELECT id, 'Token::API', '{modern(token)}', now() FROM users WHERE login='{login}' AND NOT EXISTS (SELECT 1 FROM tokens WHERE value='{modern(token)}');")
new_users = [
    ('ref_auth_locked', 'Ref', 'Locked', 'ref_auth_locked@ref.invalid', 'en', 3, False, None),
    ('ref_auth_expired', 'Ref', 'Expired', 'ref_auth_expired@ref.invalid', 'en', 1, True, '2020-01-01 00:00:00+00'),
    ('ref_auth_deleted', 'Ref', 'Deleted', 'ref_auth_deleted@ref.invalid', 'en', 5, False, None),
    ('ref_auth_revoke', 'Ref', 'Revoke', 'ref_auth_revoke@ref.invalid', 'en', 1, True, None),
    ('ref_auth_revoke_pre', 'Ref', 'RevokePre', 'ref_auth_revoke_pre@ref.invalid', 'en', 1, True, None),
    ('ref_auth_unshare', 'Ref', 'Unshare', 'ref_auth_unshare@ref.invalid', 'en', 1, True, None),
    ('ref_auth_unshare_pre', 'Ref', 'UnsharePre', 'ref_auth_unshare_pre@ref.invalid', 'en', 1, True, None),
]
for login, first, last, mail, lang, status, member, expires in new_users:
    lines.append(f"INSERT INTO users (login, firstname, lastname, mail, language, \"type\", admin, status, first_login) SELECT '{login}', '{first}', '{last}', '{mail}', '{lang}', 'User', false, {status}, false WHERE NOT EXISTS (SELECT 1 FROM users WHERE login='{login}' AND \"type\"='User');")
    # ensure member row for ref-p1 (project id 3) + role Reader id 4 when member flag
    if member:
        lines.append(f"INSERT INTO members (user_id, project_id, entity_type, entity_id) SELECT u.id, 3, NULL, NULL FROM users u WHERE u.login='{login}' AND NOT EXISTS (SELECT 1 FROM members m WHERE m.user_id=u.id AND m.project_id=3 AND m.entity_type IS NULL AND m.entity_id IS NULL);")
        lines.append(f"INSERT INTO member_roles (member_id, role_id) SELECT m.id, 4 FROM members m JOIN users u ON u.id=m.user_id WHERE u.login='{login}' AND m.project_id=3 AND m.entity_type IS NULL AND NOT EXISTS (SELECT 1 FROM member_roles mr WHERE mr.member_id=m.id AND mr.role_id=4);")
# tokens for new users (delete existing then insert deterministic)
for login, token in [(k, v) for k, v in TOKENS.items() if k not in ('ref_auth_admin','ref_auth_member','ref_auth_share','ref_auth_outsider')]:
    expires_sql = "now() - interval '1 day'" if login == 'ref_auth_expired' else 'NULL'
    lines.append(f"DELETE FROM tokens WHERE user_id IN (SELECT id FROM users WHERE login='{login}') AND type='Token::API';")
    lines.append(f"INSERT INTO tokens (user_id, type, value, created_at, expires_on) SELECT id, 'Token::API', '{modern(token)}', now(), {expires_sql} FROM users WHERE login='{login}';")
sql = "\n".join(lines) + "\n"
os.makedirs(os.path.join(root, 'evidence', 'T03', 'fixtures'), exist_ok=True)
sql_path = os.path.join(root, 'evidence', 'T03', 'fixtures', 'setup_auth_fixtures.sql')
open(sql_path, 'w', encoding='utf-8', newline='\n').write(sql)
res = subprocess.run(['docker','exec','-i','opref-db-1','psql','-U','postgres','-d','openproject','-v','ON_ERROR_STOP=1','-f','-'], input=sql, capture_output=True, text=True, encoding='utf-8')
print('sql_exit', res.returncode)
print(res.stdout[-800:])
if res.returncode != 0: print(res.stderr[-800:])
os.makedirs(os.path.join(root, '.data', 'fixtures'), exist_ok=True)
json.dump(TOKENS, open(os.path.join(root, '.data', 'fixtures', 'auth_tokens.json'), 'w', encoding='utf-8'), indent=2)
rows = psql("select u.login || '|' || u.status || '|' || t.value || '|' || coalesce(t.expires_on::text,'-') from tokens t join users u on u.id=t.user_id where u.login like 'ref_auth_%' or u.login in ('admin','ref_member','ref_share','ref_outsider') order by u.login")
print(rows)
