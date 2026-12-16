DELETE FROM sessions WHERE session_id = '2::68944ede9e46ef5bde25397b2621b0e8e5b7e745faba3f4bf8183d0b41aac3c8';
SELECT 'revoked_session_rows=' || count(*) FROM sessions WHERE session_id = '2::68944ede9e46ef5bde25397b2621b0e8e5b7e745faba3f4bf8183d0b41aac3c8';
