# T03 身份与授权（首批：真实 API Token 认证与撤权）

状态：**进行中**。本批完成 API v3 真实 API Token 身份链，并完成 **Rails/OpenProject 旧会话 Cookie 读取认证、TTL 过期、撤销与锁定/删除用户处理**，重跑 S04 的 API 客户端与浏览器旧会话部分；Rust 自己发起登录/登出（密码校验、CSRF、写会话与 Cookie）、用户组、分享接口、OAuth、外部登录、二次验证与页面基本布局尚未开始，T03 不能标记完成。

## 1. 已实现（Rust）

- `oprs-application::AuthService`：
  - 从 `settings` 读取 `api_tokens_enabled` 与 `hashed_token_pepper`；
  - 现代令牌：HMAC-SHA256(pepper 字符串, 明文) hex，与 `Token::HashedToken.hash_function` 一致；
  - 旧令牌兼容读取：SHA256(明文 + `SECRET_KEY_BASE`) hex，对应 `legacy_hash_function`（单元测试覆盖算法；“升级旧令牌值为新哈希”的写回待 T08/D03）；
  - 返回细分结果：`Authenticated` / `InvalidToken` / `UnknownUser` / `InactiveUser`。
- `oprs-store`：
  - `settings` 读取配置；
  - `tokens LEFT JOIN users` 查询：仅 `type='Token::API'`、未过期（`expires_on IS NULL OR expires_on >= now()`）、关联 `users.type='User'`；删除账号（status=5）对应原版 `token.user` 为 nil。
- `oprs-web`：
  - 真实认证路径默认开启（与 T02 测试头无关）：`Authorization: Basic base64(apikey:<token>)` 与 `Authorization: Bearer <token>`（scheme 大小写不敏感，支持小写 bearer）；
  - 失败语义对齐原版：无效 Basic → 401 + `WWW-Authenticate: Basic realm="OpenProject API"`；无效/过期 Bearer → `Bearer ..., error="invalid_token"`；锁定账号 Bearer 追加 `error_description="The user account is locked"`；已删除/未知用户 Bearer 追加 `error_description="The user identified by the token is not known"`；空 Bearer/畸形 Basic/未知 scheme 回落为“需要认证”401（带 Link 与 Bearer 头）；
  - 请求体保持 T02 的逐字节 HAL 响应与状态可见范围；分享用户真实令牌返回空集合，无权限用户真实令牌返回 403。
- T02 测试身份头仍仅在 `OPRS_ENABLE_TEST_IDENTITY=1` 时有效，用于 S01–S08 处理逻辑对照；真实认证测试以 `enable_test_identity=false` 运行。

## 2. 原版录制与夹具（隔离 opref，v18.0.2 上游）

- 夹具脚本：`tools/reference/setup_auth_fixtures.py`，生成并执行 `evidence/T03/fixtures/setup_auth_fixtures.sql`。使用确定性测试令牌（仅对隔离夹具库有效）与 pepper 计算哈希；已用现有 admin 令牌验证 HMAC 算法与原版一致。
- 用户/状态：
  - `admin`、`ref_member`（P1 Reader）、`ref_share`（仅单条工作包分享）、`ref_outsider`（无权限）；
  - `ref_auth_locked`（status=3）、`ref_auth_expired`（令牌 expires_on 已过期）、`ref_auth_deleted`（status=5）；
  - `ref_auth_revoke` / `ref_auth_unshare`：撤权操作对象；`*_pre` 为对照组。
- 快照：`ref_auth_pre.dump` SHA-256 `9787421E3AA2270A650FEE0DBEA8538F135D1E94068C364D6C9928D7C9B60EA4`；`ref_auth_post.dump` `260D007D81225EB083ACA7CB47B7073C662DD19EC379EACAFA6EE6E9A0705028`（均保存在 `.data/fixtures/`，已恢复到只读夹具库 `oprs_fixture_auth_pre` / `oprs_fixture_auth_post`，`rust_reader` 仅 SELECT）。
- 录制：
  - 前态 25 用例，连续两次（`auth_pre_run1/2`）manifest 与响应体完全一致；
  - 执行 `tools/reference/revoke_auth_fixtures.sql`：删除 `ref_auth_revoke` 的 Token::API 行、删除 `ref_auth_unshare` 的项目成员角色；
  - 后态 8 用例，连续两次（`auth_post_run1/2`）一致：撤销令牌 Basic/Bearer/详情均 401；仅移除成员授权而令牌仍有效者 403；对照组仍 200。

## 3. 验证结果

- 命令：`tools/verify_t03.sh`（容器内 fmt --check、clippy -D warnings、测试发现、`cargo test --workspace --locked`），日志 `evidence/T03/cargo-verification.txt`：
  - statuses 发现 8 项，auth 发现 4 项，无跳过；
  - workspace：auth 4 passed、statuses 8 passed、application 4 passed、web 3 passed，共 **19 passed / 0 failed / 0 ignored**。
- auth 测试（`crates/compat-tests/tests/auth.rs`，关闭测试身份头，真实访问只读夹具库，逐字节比对响应体与响应头）：
  - 真实 Basic/Bearer 认证与大小写 scheme；
  - 分享/无权限用户的真实令牌授权范围；
  - 非法凭据、oauth2 前缀、用户名密码、空 Bearer、畸形 Basic、Digest scheme、匿名、锁定/过期/删除账号；
  - 令牌撤销与成员授权移除（含前后态对照和两次录制一致性）。
- 断参照实测：参照 Web/Proxy/Cache 已停止（18081 连接拒绝），独立进程运行 `oprs-web` 只读连接夹具库（测试身份关闭）：`live-auth-pre.json` 25/25、`live-auth-post.json` 8/8，失败 0。

## 4. 原版行为发现（已复刻）

1. API v3 只接受 `Basic apikey:<token>`，`oauth2:<token>` 与登录名/密码 Basic 均 401；Bearer 接受 `opapi-` API Token。
2. Bearer 失败头比 Basic 多 `error="invalid_token"`；锁定与删除用户还有不同 `error_description`（见上）；过期/不存在令牌无描述。
3. 空 Bearer、不可解码 Basic、未知 scheme 不返回“凭据错误”，而是回落为未认证 401（带 Link 与无 error 的 Bearer 挑战头）。
4. 撤权两种状态要区分：删除令牌 → 凭据失败 401；保留令牌但移除项目角色 → 凭据有效但无权限 403。

## 5. Rails 会话 Cookie 兼容（第二批）

### 已实现

- `AuthService::authenticate_session_cookie`：读取 settings 的 `session_cookie_name`、`session_ttl_enabled`、`session_ttl`；解析 Cookie 头（支持多 Cookie、引号包围）；按 `Rack::Session::SessionId#private_id = "2::" + SHA256(cookie_value)` 查 `sessions` 表。
- `oprs-store::find_session`：`sessions LEFT JOIN users (type='User')` 读取 `user_id`、`updated_at` 与用户记录；用户为删除状态/缺失时映射为 404 NotFound，锁定用户在会话认证阶段放行、由授权层返回 403 MissingPermission（与原版一致）。
- TTL：`session_ttl_enabled && session_ttl >= 5` 时，`updated_at + ttl < now` 判为过期，返回原版一致的 `401 text/plain "unauthorized"`（带无 error 的 Bearer 质询头，无 Link）；未知/不存在 Cookie 回落为未认证 401 HAL（带 Link）。
- 会话撤销：删除 `sessions` 行后原 Cookie 立即变为未认证 401。
- 说明：TTL 判定使用 `sessions.updated_at` 列；正常 Rails 会话该列与 Marshal data 内 `updated_at` 同步（登录实测相差约 13ms）。会话 Marshal 二进制解析尚未实现（认证仅需 `user_id` 列，原版 `Sessions::SqlBypass` 已写入该列）；旧数据中 `user_id` 列为空但 Marshal 内有 `user_id` 的极端行、以及由 Rust 写回 Rails 可读 Marshal 会话，待后续补齐并在 D03 复测。

### 夹具与录制

- 夹具脚本：`tools/reference/setup_session_fixtures.rb`，确定性 Cookie 映射见 `evidence/T03/fixtures/session_info.json`。
- 快照：`ref_session_pre.dump` SHA-256 `34D73D09EF48814DCE80C78F944D9F26193354D273424D8C8CBAE11EF1DA6767`；`ref_session_post.dump` `78B3D9664A8E1F79A6C8E25AF2F70D5AA665FC072DD794A8D98A1DB9DC5146B4`（恢复到只读夹具库 `oprs_fixture_session_pre/post`；为使夹具不随真实时间老化，有效会话行 `updated_at` 恢复后置为远期，过期行保持 1 小时前）。
- 录制：前态 11 用例两次一致（有效成员集合/详情/多 Cookie、分享用户、无权限、锁定、删除、过期、未知 Cookie、撤销前、第二有效会话）；执行 `tools/reference/revoke_session_fixture.sql` 删除撤销对象会话行后，后态 3 用例两次一致（撤销后 401、有效会话仍 200、过期仍 401 plain）。

### 原版行为发现

1. 过期会话不是 HAL 错误：返回 `401`、`Content-Type: text/plain; charset=utf-8`、正文 `unauthorized`、无 Link，仅 Bearer 质询头。
2. 会话指向已删除用户（status=5）返回 HAL 404 NotFound；指向锁定用户时认证通过但授权失败返回 403 MissingPermission。
3. 未知 Cookie 与匿名请求相同：401 HAL Unauthenticated（需要认证）。

### 验证增量

- `tools/verify_t03.sh`：auth 测试发现 6 项；workspace 共 **21 passed / 0 failed / 0 ignored**（auth 6、statuses 8、application 4、web 3）。
- 断参照实测：`live-session-pre.json` 11/11、`live-session-post.json` 3/3，失败 0。

## 6. T03 未完成（后续）

- Rust 发起登录/登出：`user_passwords` bcrypt 密码校验、CSRF、写 Rails 可读 Marshal 会话与 Cookie、登录失败/强制改密。
- 旧会话中 `user_id` 列为空的 Marshal 回退解析与双向会话互读（D03）。
- 用户组、成员/分享管理接口、OAuth/OIDC/SAML/LDAP 外部登录、二次验证、页面基本布局。
- 旧令牌哈希命中后的写回升级与真实令牌生命周期管理接口（属 T04/T08）。
