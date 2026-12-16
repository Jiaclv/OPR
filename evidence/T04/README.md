# T04 读取与查询（首批：API 根与当前用户）

状态：**进行中**。本批完成 `GET /api/v3`（RootRepresenter）与 `GET /api/v3/users/me`（UserRepresenter）；其余读取入口（项目、工作包、查询/视图、类型/优先级/角色/配置、附件元数据、新闻/Wiki/版本/活动、模块扩展、搜索等）尚未迁移，T04 不能标记完成。

## 1. 已实现

- `GET {url_root}/api/v3`：
  - 字段顺序与内容：`_type:"Root"`、`instanceName`（`settings.app_title`，默认 OpenProject）、仅管理员输出 `coreVersion:"18.0.2"`、`_links`；
  - 链接顺序与条件：`self`、`configuration`、`memberships`（当前用户任一项目拥有 `view_members` 或 `manage_members` 时）、`priorities`、`relations`、`statuses`、`time_entries`、`types`、`user`（已登录含 `title` 为格式化姓名）、`userPreferences`、`workPackages`；
  - 认证复用 T03 真实链路（Bearer/Basic API Token、会话 Cookie、过期会话 401 plain、匿名/无效凭据 401 HAL、`/opref` 前缀）。
- `GET {url_root}/api/v3/users/me`：
  - 复刻 `UsersAPI` 的 `id == "me"` 分支（`User.current`）与 `UserRepresenter`/`PrincipalRepresenter` 字段顺序：`_type,id,name,createdAt,updatedAt,login,[admin],firstName,lastName,email,avatar,status,identityUrl,language,_links`；
  - 姓名按 `settings.user_format` 格式化（已支持 firstname_lastname、lastname_firstname、lastname_n_firstname、lastname_comma_firstname、firstname、username）；
  - 管理员额外输出 `admin:true`、`memberships` 链接、`updateImmediately`（PATCH）、`lock`（POST）或 `unlock`（DELETE）；非管理员不输出 admin/update/lock；
  - 头像：Gravatar URL `http://gravatar.com/avatar/{md5(lower(email))}?default=404&secure=false`（与参照端 HTTP 配置一致；HTTPS 下 secure 参数形态尚未验证）；
  - 时间戳：SQL `to_char(... AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"')`，与参照端毫秒格式逐字节一致；
  - 授权过滤：仅在 `view_members/manage_members` 任一项目权限（含管理员/公共项目非成员角色规则）时输出 `memberships` 链接。
- 新增存储层读取：`instance_settings`（app_title、user_format）、`user_profile`、`user_can_view_members_in_any_project`；应用层 `root_view`/`me_view` 复用现有认证与错误语义。

## 2. 原版录制与夹具

- 脚本：`tools/reference/record_root_me.py`；录制 `evidence/T04/reference/root_me_run1/2` 共 18 用例，两次完全一致：
  - root（8）：admin/member/share/outsider Bearer、匿名、无效 Bearer、有效成员会话、过期会话；
  - users/me（10）：admin Bearer、admin Basic(apikey)、member/share/outsider Bearer、匿名、无效 Bearer、成员会话、分享用户会话、过期会话。
- 快照 `ref_t04.dump` SHA-256 `09162A3570B9EA4C099884933BDCF8D3A0102D64334BC6422E15296C27A05D2B`（`.data/fixtures/`），恢复到只读夹具库 `oprs_fixture_t04`（`rust_reader` 仅 SELECT；有效会话行时间戳置为远期以防测试老化，过期行保持 1 小时前）。
- 关键原版行为：root 对任何已登录用户均 200（无项目权限的 outsider 也有 root，只是无 memberships 链接）；匿名/无效凭据 401；过期会话 401 `text/plain "unauthorized"`；/users/me 对已登录用户均返回自身信息；管理员字段与链接只在管理员查看时出现。

## 3. 验证

- 兼容测试 `crates/compat-tests/tests/root_me.rs`（2 个测试覆盖 18 用例，关闭测试身份头，真实 Token/会话请求只读夹具库，逐字节比对响应体与核心响应头）：通过。
- `tools/verify_t04.sh` 日志 `evidence/T04/cargo-verification.txt`：fmt/clippy 通过；测试发现 statuses 8、auth 6、login 2、root_me 2，无跳过；`cargo test --workspace --locked` 共 **26 passed / 0 failed / 0 ignored**（auth 6、login 2、root_me 2、statuses 8、application 5、web 3）。

## 4. 未完成（T04 其余）

- `GET /api/v3/users/{id}`（可见性规则与缓存）、`GET /api/v3/users`（管理员列表/筛选/分页）。
- 项目读取：`/api/v3/projects`（过滤/分页/jumpTo/可见范围）、`/api/v3/projects/{id}`（描述 Markdown 渲染、祖先、状态、收藏等动态链接）。
- 工作包读取：列表、详情（含大量嵌入资源、schema、可执行操作、时间戳历史查询）、表单/描述接口。
- 查询/视图/筛选/排序列/分组、类型/优先级/角色/配置/项目状态、附件元数据、新闻/Wiki/版本/关系/活动/通知，以及 34 个模块的扩展读取入口。
- OpenAPI/spec 端点、ETag/缓存头、完整 168 语言目录与 HTTPS 头像 URL 校验。