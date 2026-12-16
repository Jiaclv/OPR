INSERT INTO users (login, firstname, lastname, mail, language, "type", admin, status, first_login)
SELECT 'ref_lang_de','Ref','LangDe','ref_lang_de@ref.invalid','de','User',false,1,false
WHERE NOT EXISTS (SELECT 1 FROM users WHERE login='ref_lang_de' AND "type"='User');
INSERT INTO users (login, firstname, lastname, mail, language, "type", admin, status, first_login)
SELECT 'ref_lang_zh','Ref','LangZh','ref_lang_zh@ref.invalid','zh-CN','User',false,1,false
WHERE NOT EXISTS (SELECT 1 FROM users WHERE login='ref_lang_zh' AND "type"='User');
INSERT INTO users (login, firstname, lastname, mail, language, "type", admin, status, first_login)
SELECT 'ref_lang_de_outsider','Ref','LangDeOut','ref_lang_de_out@ref.invalid','de','User',false,1,false
WHERE NOT EXISTS (SELECT 1 FROM users WHERE login='ref_lang_de_outsider' AND "type"='User');
INSERT INTO users (login, firstname, lastname, mail, language, "type", admin, status, first_login)
SELECT 'ref_lang_zh_outsider','Ref','LangZhOut','ref_lang_zh_out@ref.invalid','zh-CN','User',false,1,false
WHERE NOT EXISTS (SELECT 1 FROM users WHERE login='ref_lang_zh_outsider' AND "type"='User');
INSERT INTO members (user_id, project_id, entity_type, entity_id)
SELECT u.id, 3, NULL, NULL FROM users u
WHERE u.login IN ('ref_lang_de','ref_lang_zh')
  AND NOT EXISTS (SELECT 1 FROM members m WHERE m.user_id=u.id AND m.project_id=3 AND m.entity_type IS NULL AND m.entity_id IS NULL);
INSERT INTO member_roles (member_id, role_id)
SELECT m.id, 4 FROM members m JOIN users u ON u.id=m.user_id
WHERE u.login IN ('ref_lang_de','ref_lang_zh') AND m.project_id=3 AND m.entity_type IS NULL
  AND NOT EXISTS (SELECT 1 FROM member_roles mr WHERE mr.member_id=m.id AND mr.role_id=4);
SELECT login, language FROM users WHERE login LIKE 'ref_lang%' ORDER BY login;
