
require 'json'

admin = User.find_by!(login: 'admin')
admin.password = 'RefAdmin_2026!Pass'
admin.password_confirmation = 'RefAdmin_2026!Pass'
admin.first_login = false
admin.language = 'en'
admin.save!

def ensure_user(login, firstname, lastname, mail, password)
  u = User.find_by(login: login) || User.new
  u.login = login
  u.firstname = firstname
  u.lastname = lastname
  u.mail = mail
  u.language = 'en'
  u.password = password
  u.password_confirmation = password
  u.status = 1
  u.admin = false
  u.first_login = false
  u.save!
  u
end

member = ensure_user('ref_member', 'Ref', 'Member', 'ref_member@ref.invalid', 'RefPass_member_2026!')
share = ensure_user('ref_share', 'Ref', 'Share', 'ref_share@ref.invalid', 'RefPass_share_2026!')
outsider = ensure_user('ref_outsider', 'Ref', 'Outsider', 'ref_outsider@ref.invalid', 'RefPass_outsider_2026!')
p2member = ensure_user('ref_p2member', 'Ref', 'P2Member', 'ref_p2member@ref.invalid', 'RefPass_p2member_2026!')

# Hide seeded demo projects so non-member built-in roles do not leak permissions.
Project.where(identifier: %w[demo-project your-scrum-project]).update_all(public: false)

def ensure_project(name, identifier)
  p = Project.find_by(identifier: identifier)
  unless p
    p = Project.create!(name: name, identifier: identifier, public: false, active: true, workspace_type: 'project')
  end
  p.update!(public: false, active: true)
  unless p.enabled_modules.exists?(name: 'work_package_tracking')
    p.enabled_modules.create!(name: 'work_package_tracking')
  end
  p
end

p1 = ensure_project('Reference P1', 'ref-p1')
p2 = ensure_project('Reference P2', 'ref-p2')

# Dataset A: deterministic statuses (id != position order, colored/uncolored, closed, default, db readonly, excluded, null position)
fixtures = {
  1  => ['A-01 To do default', 'to_do', true, 5, 92, 0, false, false, 0],
  2  => ['A-02 In progress colored', 'in_progress', false, 2, 145, 40, false, false, 0],
  3  => ['A-03 Closed no color', 'closed', false, 1, nil, 100, false, false, 0],
  4  => ['A-04 Readonly db flag', 'to_do', false, 4, 11, 20, true, false, 20],
  5  => ['A-05 Excluded totals', 'to_do', false, 3, 6, 10, false, true, 10],
  6  => ['A-06 No position', 'to_do', false, nil, 20, 0, false, false, 0],
  7  => ['A-07 Closed rejected', 'closed', false, 7, 28, 0, false, false, 0],
  8  => ['A-08 In progress 2', 'in_progress', false, 6, 127, 50, false, false, 0],
  9  => ['A-09 To do 9', 'to_do', false, 9, 108, 30, false, false, 0],
  10 => ['A-10 To do 8', 'to_do', false, 8, 101, 90, false, false, 0],
  11 => ['A-11 To do 11', 'to_do', false, 11, 30, 70, false, false, 0],
  12 => ['A-12 Closed 12', 'closed', false, 12, 18, 100, false, false, 0],
  13 => ['A-13 On hold', 'to_do', false, 13, 138, 0, false, false, 0],
  14 => ['A-14 Rejected 14', 'closed', false, 14, 28, 0, false, false, 0]
}
fixtures.each do |id, (name, category, is_default, position, color_id, ratio, readonly, excluded, _x)|
  st = Status.find(id)
  st.update_columns(
    name: name, category: category, is_default: is_default, position: position,
    color_id: color_id, default_done_ratio: ratio, is_readonly: readonly,
    excluded_from_totals: excluded, updated_at: Time.now.utc
  )
end

# Memberships
reader = Role.find_by!(name: 'Reader')
wp_viewer = Role.find_by!(name: 'Work package viewer')
type = Type.find_by(name: 'Task') || Type.order(:id).first
status1 = Status.find(1)
priority = IssuePriority.order(:position).first

def ensure_wp(p1, type, status1, priority, admin, subject)
  wp = WorkPackage.find_by(project: p1, subject: subject)
  wp ||= WorkPackage.new(project: p1, type: type, status: status1, priority: priority, author: admin, subject: subject)
  wp.status = status1
  wp.save!
  wp
end
wp1 = ensure_wp(p1, type, status1, priority, admin, 'Ref share target WP')
wp2 = ensure_wp(p1, type, status1, priority, admin, 'Ref second WP')

def ensure_member(project, principal, entity: nil, roles:)
  m = Member.find_by(project: project, user_id: principal.id, entity_type: entity&.class&.name, entity_id: entity&.id)
  m ||= Member.new(project: project, principal: principal, entity: entity)
  m.roles = roles
  m.save!
  m
end

ensure_member(p1, member, roles: [reader])
ensure_member(p2, p2member, roles: [reader])
ensure_member(p1, share, entity: wp1, roles: [wp_viewer])

tokens = {}
[admin, member, share, outsider, p2member].each do |u|
  tokens[u.login] = Token::API.create_and_return_value(u)
end

File.write('/tmp/ref_tokens.json', JSON.pretty_generate(tokens))
info = {
  p1: p1.id, p2: p2.id, wp1: wp1.id, wp2: wp2.id,
  users: {admin: admin.id, member: member.id, share: share.id, outsider: outsider.id, p2member: p2member.id},
  members: Member.order(:id).pluck(:id, :user_id, :project_id, :entity_type, :entity_id)
}
File.write('/tmp/ref_fixture_info.json', JSON.pretty_generate(info))
puts JSON.pretty_generate(info)
puts 'TOKENS_OK'
