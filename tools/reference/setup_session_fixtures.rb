require "base64"
require "digest"

def mk_session(cookie, login, updated_at)
  conn = ActiveRecord::Base.connection
  uid = conn.select_value("SELECT id FROM users WHERE login = #{conn.quote(login)} LIMIT 1").to_i
  raise "no user #{login}" if uid <= 0
  sid = "2::" + Digest::SHA256.hexdigest(cookie)
  data = Base64.strict_encode64(Marshal.dump({ "user_id" => uid, "updated_at" => updated_at }))
  conn.execute("DELETE FROM sessions WHERE session_id = #{conn.quote(sid)}")
  conn.execute("INSERT INTO sessions (session_id, data, user_id, updated_at) VALUES (#{conn.quote(sid)}, #{conn.quote(data)}, #{uid}, #{conn.quote(updated_at)})")
  sid
end

ActiveRecord::Base.connection.execute("DELETE FROM sessions")
now = Time.now.utc
sessions = {
  "valid_member" => ["a1b2c3d4e5f60718293a4b5c6d7e8f90", "ref_member", now],
  "valid_share" => ["b1b2c3d4e5f60718293a4b5c6d7e8f90", "ref_share", now],
  "valid_outsider" => ["c1b2c3d4e5f60718293a4b5c6d7e8f90", "ref_outsider", now],
  "valid_locked" => ["d1b2c3d4e5f60718293a4b5c6d7e8f90", "ref_auth_locked", now],
  "valid_deleted" => ["e1b2c3d4e5f60718293a4b5c6d7e8f90", "ref_auth_deleted", now],
  "expired_member" => ["f1b2c3d4e5f60718293a4b5c6d7e8f90", "ref_member", now - 3600],
  "revoke_member" => ["11b2c3d4e5f60718293a4b5c6d7e8f90", "ref_member", now],
  "valid_member_second" => ["a2b2c3d4e5f60718293a4b5c6d7e8f90", "ref_member", now - 300]
}
info = {}
sessions.each do |name, (cookie, login, updated_at)|
  sid = mk_session(cookie, login, updated_at)
  info[name] = { cookie: cookie, login: login, session_id: sid, updated_at: updated_at.iso8601 }
end
File.write("/tmp/session_info.json", JSON.pretty_generate(info))
puts "SESSIONS_OK #{info.keys.join(',')}"
