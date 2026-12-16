DELETE FROM tokens WHERE user_id = (SELECT id FROM users WHERE login='ref_auth_revoke') AND type='Token::API';
DELETE FROM member_roles WHERE member_id IN (SELECT id FROM members WHERE user_id = (SELECT id FROM users WHERE login='ref_auth_unshare') AND project_id = 3);
SELECT 'revoked_tokens=' || count(*) FROM tokens WHERE user_id = (SELECT id FROM users WHERE login='ref_auth_revoke');
SELECT 'unshare_roles=' || count(*) FROM member_roles WHERE member_id IN (SELECT id FROM members WHERE user_id = (SELECT id FROM users WHERE login='ref_auth_unshare'));
