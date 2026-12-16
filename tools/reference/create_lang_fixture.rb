
def ensure_user(login, firstname, lastname, mail, language, password)
  u = User.find_by(login: login) || User.new
  u.login = login
  u.firstname = firstname
  u.lastname = lastname
  u.mail = mail
  u.language = language
  u.password = password
  u.password_confirmation = password
  u.status = 1
  u.admin = false
  u.first_login = false
  u.save!
  u
end

admin = User.find_by!(login: 'admin')
de = ensure_user('ref_lang_de', 'Ref', 'LangDe', 'ref_lang_de@ref.invalid', 'de', 'RefPass_langde_2026!')
zh = ensure_user('ref_lang_zh', 'Ref', 'LangZh', 'ref_lang_zh@ref.invalid', 'zh-CN', 'RefPass_langzh_2026!')
de_out = ensure_user('ref_lang_de_outsider', 'Ref', 'LangDeOut', 'ref_lang_de_out@ref.invalid', 'de', 'RefPass_langdeout_2026!')

p1 = Project.find_by!(identifier: 'ref-p1')
reader = Role.find_by!(name: 'Reader')
[de, zh].each do |u|
  m = Member.find_by(project: p1, user_id: u.id, entity_type: nil) || Member.new(project: p1, principal: u)
  m.roles = [reader]
  m.save!
end

zh_out = ensure_user('ref_lang_zh_outsider', 'Ref', 'LangZhOut', 'ref_lang_zh_out@ref.invalid', 'zh-CN', 'RefPass_langzhout_2026!')
tokens = {}
[admin, de, zh, de_out, zh_out].each { |u| tokens[u.login] = Token::API.create_and_return_value(u) }
File.write('/tmp/prefix_tokens.json', JSON.pretty_generate(tokens))
puts 'PREFIX_TOKENS_2_OK'
