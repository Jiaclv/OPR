# T04 读取与查询（首批：API 根与当前用户）

状态：**进行中**。已实现 `GET /api/v3`（RootRepresenter）、`GET /api/v3/users/me`、`GET /api/v3/users/{id}`（UserRepresenter）、`GET /api/v3/projects/{id}`（ProjectRepresenter，支持 id 与 identifier）、`GET /api/v3/types`、`/api/v3/types/{id}`、`/api/v3/priorities`、`/api/v3/priorities/{id}`；其余读取入口（项目、工作包、查询/视图、角色/配置、附件元数据、新闻/Wiki/版本/活动、模块扩展、搜索等）尚未迁移，T04 不能标记完成。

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

## 2b. 类型与优先级读取（第二批）

### 已实现

- `GET /api/v3/types`、`GET /api/v3/types/{id}`：
  - 授权复刻 `TypesAPI`：需要任一项目拥有 `view_work_packages` 或 `manage_types`（项目级，不含工作包分享；分享用户/无权限用户 403，匿名 401，过期会话 401 plain）；
  - 字段顺序：`_type,id,name,description,color,position,isDefault,isMilestone,createdAt,updatedAt,_links.self`；
  - `isDefault` 按 `type_variants.enabled_in_new_projects` 判定，`color` 取 colors.hexcode（可空），按 position 升序；时间戳使用 UTC 毫秒格式；缺失/非法 ID 返回 404 NotFound。
- `GET /api/v3/priorities`、`GET /api/v3/priorities/{id}`：
  - 授权复刻 `authorize_in_any_work_package(:view_work_packages)`：分享用户在工作包上有权限时 200，无权限用户 403，匿名 401；
  - 查询 `enumerations WHERE type='IssuePriority'` 按 position 升序；字段顺序：`_type,id,name,position,color,isDefault,isActive,_links.self`；缺失/非法 ID 返回 404。
- 新增 `StatusRepository`/应用服务方法：`user_has_types_permission_in_any_project`、`list_types`、`find_type`、`list_priorities`、`find_priority`；Web 新增 Handler 与路由，复用现有认证/错误/前缀逻辑。

### 录制与验证

- 脚本 `tools/reference/record_types_priorities.py`；录制 `evidence/T04/reference/types_priorities_run1/2` 共 26 用例，两次一致（Types 列表/详情/缺失/非法 ID/分享与无权限/匿名/无效凭据/会话/过期会话；Priorities 列表/详情/缺失/非法 ID/分享 200/无权限 403/匿名/会话/过期会话）。
- 兼容测试 `crates/compat-tests/tests/types_priorities.rs`（2 个测试覆盖 26 用例，连接 `oprs_fixture_t04` 只读库，逐字节比对响应体与核心响应头）：通过。

## 2c. 用户详情读取（第三批）

### 已实现

- `GET /api/v3/users/{id}`（`/users/me` 仍由静态路由优先处理）：
  - 可见范围复刻 `User.visible.find_by_unique!`：管理员可见所有未删除 User（含锁定/已注册）；非管理员可见自己、同一可见项目（活跃且公开，或当前用户在该项目有任意成员记录含工作包分享）的其他成员、以及同组用户（group_users）；其余 404 NotFound（含被删除用户、无项目成员关系的锁定用户、缺失/非法 ID）；匿名/无效凭据 401，过期会话 401 plain。
  - 字段过滤复刻 `UserRepresenter` 的 `cache_if`：
    - 非管理员查看他人：仅 `_type,id,name,avatar,_links.self,showUser`；
    - 查看自己：输出登录名、姓名、邮箱、状态、identityUrl、language、时间戳等，但不含 `admin` 字段、无管理员操作链接；
    - 管理员查看他人：输出全部字段（含 `admin:false/true`、邮箱、状态、时间戳、identityUrl:null）、`memberships` 链接、`updateImmediately`；活跃目标有 `lock`、锁定目标无 `showUser` 且有 `unlock`。
  - `UserView` 的 status/identityUrl 改为可省略类型（identityUrl 允许“省略”与“显式 null”区分）。
- 存储层新增 `visible_user_profile(viewer, id)`：整合可见性谓词与档案查询；应用层 `user_detail_view` 与 `me_view` 共用 `build_user_view` 字段过滤逻辑。

### 录制与验证

- 脚本 `tools/reference/record_user_detail.py`；录制 `evidence/T04/reference/user_detail_run1/2` 共 25 用例，两次一致：管理员查看普通/分享/锁定/已删除/缺失/非法/自己；成员查看自己/分享用户/锁定/已删除/缺失/非法/管理员/p2member；分享用户查看成员/自己/锁定；无权限用户查看他人/自己/锁定；匿名、无效凭据、成员会话、过期会话。
- 兼容测试 `crates/compat-tests/tests/user_detail.rs`（1 个测试覆盖 25 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2d. 项目详情读取（第四批）

### 已实现

- `GET /api/v3/projects/{id}`（同时接受数字 ID 与 identifier，不区分大小写）：
  - 可见范围复刻 `ProjectsAPI`：管理员可读任意项目；已登录非管理员仅可见活跃且（公开或自己有任何成员记录，含工作包分享实体成员）的项目；其余 404；匿名/无效凭据 401、过期会话 401 plain。
  - 字段顺序：`favorited,[_embedded],[_type,id,identifier,name,active,public,\`description\`,createdAt,updatedAt,\`statusExplanation\`,]_links`；`description/statusExplanation` 仅在 `view_project` 权限存在时输出（DB NULL 按原版输出 `raw:"",html:""`）；`status` 嵌入对象与链接仅在 `view_project` 时出现，`status_code` 映射 on_track/at_risk/off_track/not_started/finished/discontinued 并输出 `_type:"ProjectStatus"` 嵌入与 `href`/title；`status_code` 为空时状态链接为 `{"href":null}`。
  - 链接顺序与权限：`self`、`createWorkPackage/createWorkPackageImmediately`（`add_work_packages`）、`workPackages`（`view_work_packages`）、`storages`（`view_file_links`，当前为空数组）、`categories`、`versions`（`view_work_packages||manage_versions`）、`memberships`（`view_members`）、`types`（`view_work_packages||manage_types`）、`update/updateImmediately`（`edit_project`）、`delete`（仅管理员）、`favor/disfavor`（按登录状态与 favorited，且字段顺序为 `{"method","href"}`）、`schema`、`status`（`view_project`）、`ancestors`、`projectStorages`（filters 查询串）、`parent`。
  - 项目权限由存储层 `project_permissions` 按角色权限、项目启用模块（work_package_tracking）、公共项目内置角色规则与管理员授权计算；`favorited` 读取 `favorites` 表。
  - 限制：`description/statusExplanation` 的 Markdown→HTML 目前只实现纯文本段落（转义并包裹 `<p class="op-uc-p">`；空字符串/单段落与录制一致），复杂 Markdown 与 `render` 管线尚未移植；`ancestors`/`parent` 目前仅验证无父项目场景（固定输出 [] / {"href":null}），有父子层级项目待补。

### 录制与验证

- 脚本 `tools/reference/record_project_detail.py`；录制 `evidence/T04/reference/project_detail_run1/2` 共 16 用例，两次一致：成员/管理员/分享用户/无权限用户查看 P1、管理员查看含描述与 on_track 状态的 Demo 项目、identifier 访问、成员查看 P2/Demo/缺失/非法、匿名、无效凭据、成员会话、过期会话。
- 兼容测试 `crates/compat-tests/tests/project_detail.rs`（1 个测试覆盖 16 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2e. 项目状态标识与配置读取（第五批）

### 已实现

- `GET /api/v3/project_statuses/{id}`：6 个状态标识（on_track/at_risk/off_track/not_started/finished/discontinued）输出 `ProjectStatus` HAL 与 self 链接；未知标识 404；任意已登录用户可读（无权限 outsider 也 200）；匿名/无效凭据 401、过期会话 401 plain。
- `GET /api/v3/configuration`：
  - 允许未认证访问（复刻 `allowed_unauthenticated_route?`）：无凭据时以数据库 AnonymousUser（id 2，姓名 Anonymous）生成嵌入偏好并返回 200；无效 Bearer 仍 401、过期会话 401 plain。
  - 顶层字段与顺序：`_type,maximumAttachmentFileSize,maximumAPIV3PageSize,perPageOptions,dateFormat,durationFormat,timeFormat,userDefaultTimezone,startOfWeek,hoursPerDay,daysPerMonth,hostName,activeFeatureFlags,availableFeatures,triallingFeatures,allowedLinkProtocols,wikisAvailable,_embedded.userPreferences,_links`；`hostName` 取服务配置的 OPENPROJECT_HOST__NAME；配置项从 settings 读取并套用原版默认（attachment_max_size KB→bytes、分页选项、时长格式、天数、协议列表；DB 中 allowed_link_protocols 为空时回落默认 http/https/mailto）。
  - 嵌入 `UserPreferences`：默认值（Etc/UTC、布尔项、每日提醒 08:00、即时提醒、暂停提醒、工作日 1–5）并从 `user_preferences.settings` JSONB 读取常见覆盖键，`notification_settings` 行映射为 `notifications`（管理员全局行输出 1 条，成员等为空数组）；链接 self/user/updateImmediately。
  - 限制：`activeFeatureFlags` 当前固定为基线列表（未按环境变量动态推导）；日期/时间格式个人覆盖、个人设置中 pause_reminders 额外键、通知设置项目外键非空时的 project 链接形态未单独验证；availableFeatures/triallingFeatures 无企业令牌固定为空（授权边界）。

### 录制与验证

- 脚本 `tools/reference/record_misc_reads.py`；录制 `evidence/T04/reference/misc_reads_run1/2` 共 20 用例，两次一致：6 个状态码 + bogus + outsider + 匿名/无效/会话/过期会话；配置 admin/member/share/outsider/匿名/无效凭据/成员会话/过期会话。
- 兼容测试 `crates/compat-tests/tests/misc_reads.rs`（2 个测试覆盖 20 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2f. 用户与项目列表读取（第六批）

### 已实现

- `GET /api/v3/users`（管理员分页列表）：
  - 权限复刻 `authorize_globally(:manage_user)`：当前按活动管理员判定（普通成员/分享用户/无权限用户 403 MissingPermission；匿名 401、无效令牌 401 invalid_token、过期会话 401 plain；会话成员 403）。
  - 集合范围为 `User.user.visible` 的浏览器可见结果：`type = 'User'` 且 `status <> 5`（排除 SystemUser/AnonymousUser/DeletedUser/Group 与已删除用户）；管理员默认顺序 `id DESC`。
  - 分页复刻 `OffsetPaginatedCollection`：`offset` 默认 1（Ruby `to_i` 语义，非数字或 0 归 1）；`pageSize` 默认 settings `per_page_options` 首项 20，`-1` 或超过 `apiv3_max_page_size` 截断为最大值（夹具 1000），`abc` 视为 0（空元素但保留 nextByOffset）。集合字段顺序 `_type,total,count,pageSize,offset,_embedded,_links`；链接 self/jumpTo/changeSize/previousByOffset/nextByOffset，查询串按 Rails `to_query` 排序（filters, offset, pageSize, sortBy）并按表单编码（空格→`+`，`~` 保留，其余非未保留字符百分号编码）。
  - 过滤（实现子集）：`status`（`=`/`!`，active/registered/locked/invited/deleted → 1–5）；`login`（`=`/`!` 精确 IN/NOT IN，`~`/`!~` 按空白分词 ILIKE AND）。规范化后的 filters JSON 回写链接（`operator,values` 顺序，v3 属性名）。
  - 错误路径：filters 非法 JSON/结构 → 400 InvalidQuery `The query parameter 'filters' is missing or malformed.`；未知过滤器 → `Filters Bogus filter does not exist.`；login 非法操作符 → `Filters Username is not set to one of the allowed values.`；sortBy 非法 → `The query parameter 'sortBy' is missing or malformed.`；未知排序键 → `Orders Bogus does not exist.`。
  - 排序（实现子集）：`id`、`login`、`admin`、`mail`、`firstname`、`lastname`、`createdAt`、`lastLoginOn` 的 asc/desc，保留原版 `sortBy` 规范化回写与附加 `id DESC` 次序键。
  - 元素复用 UserRepresenter 管理员视角全字段输出（含 admin/memberships/updateImmediately/lock|unlock）。
  - 限制：未实现 name/any_name_attribute/group/member/blocked/consented_at/custom_field 过滤器、NameOrder/GroupOrder/CustomFieldOrder、`select` SQL 投影与字段裁剪、非管理员全局 manage_user 角色授权。
- `GET /api/v3/projects`（可见项目分页列表）：
  - 可见范围：管理员可见全部项目（含非活跃）；已登录非管理员仅 `active = true AND (public = true OR 存在成员记录含实体分享)`；匿名为 401。元素复用 ProjectRepresenter，但列表元素**不嵌入 `_embedded.status`**（与原版列表一致），其余字段/链接与项目详情一致。
  - 默认顺序 `id DESC`；分页/链接规则与用户列表一致；集合 `_links` 末尾追加 `representations`（`/projects.csv?...`、`/projects.xls?...`，title CSV/XLS，type text/csv、application/vnd.ms-excel）。
  - 过滤：`active`（`=`，值仅接受 `t`/`f`，其他值 → `Filters Active filter has invalid values.`）；`name_and_identifier`（`=`/`!`/`~`/`**`/`!~`，对 identifier/name 做 LOWER 等值或 LIKE 包含，链接中规范化为 `nameAndIdentifier`）。
  - 排序：`id`、`name`、`identifier`、`createdAt`、`updatedAt`、`public`、`lft` 的 asc/desc。
  - 限制：未实现其余项目过滤器、`select` 投影、状态/阶段/最近活动等扩展排序键、CSV/XLS 实际导出字节；非根路径前缀下的列表链接只有常规拼接未单独录制。

### 录制与验证

- 脚本 `tools/reference/record_lists.py`；录制 `evidence/T04/reference/lists_run1/2` 共 45 用例，两次一致（首次录制期间参照端会话超过 TTL，导致 session_member 用例两次结果不同；重新执行 `setup_session_fixtures.rb` 刷新确定性会话后两次重录一致）。
- 兼容测试 `crates/compat-tests/tests/lists.rs`（2 个测试分别覆盖 users 25 用例、projects 20 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2g. 角色读取（第七批）

### 已实现

- `GET /api/v3/roles`：`authorize_in_any_project([:view_members, :manage_members])` 授权（当前以仓库现有 `user_can_view_members_in_any_project` 复刻；夹具中管理员 200，成员/分享/无权限/成员会话 403；匿名 401、无效令牌 401 invalid_token、过期会话 401 plain）。
  - 无分页集合（`UnpaginatedCollection`）：`_type,total,count,_embedded.elements,_links`；默认 `ORDER BY id DESC` 返回全部 12 个角色（含内置 ProjectRole 与 GlobalRole）；`offset`/`pageSize` 被忽略；self 链接固定带规范化 `filters` 参数（如 `/api/v3/roles?filters=%5B%5D`）。
  - 元素为 `RoleRepresenter` 最小字段：`_type:Role,id,name,_links.self(href,title=name)`。
  - 过滤（实现子集）：`name`（`~`/`**` ILIKE 包含、`!~` NOT ILIKE、`=` IN 精确）；`type`（`=`/`!`，值 `global`→GlobalRole、`project`→ProjectRole）；`unit`（`=` project（ProjectRole 且 builtin=0）/system（GlobalRole），`!` 取反仅比较 type）；`grantable`（`=`/`!`，值 `t`→builtin IN (0)、`f`→builtin IN (1,2)）。链接回写规范化 filters JSON。
  - 错误：filters 格式错误 → 400 `The query parameter 'filters' is missing or malformed.`；未知过滤键 → `Filters Bogus filter does not exist.`；sortBy 格式错误 → 400 malformed；Roles Query 未注册任何排序键，任意合法 sortBy 键 → `Orders ID does not exist.`（`id` 特判为大写 `ID`）。
  - 限制：`allows_becoming_assignee` 过滤（需关联 role_permissions）未实现；过滤非法值/非法操作符的本地化错误文案未逐字对照（未录制）；reducer 角色可见性（`Role.visible`）原版 Index 未使用，保持返回全部角色。
- `GET /api/v3/roles/{id}`：授权先于查找（无权限用户对存在/缺失 ID 均 403）；管理员读取 1、12 成功，未知 999 及非法 abc 返回 404；输出同上最小 Role 表示。

### 录制与验证

- 脚本 `tools/reference/record_roles.py`；录制 `evidence/T04/reference/roles_run1/2` 共 32 用例，两次一致（首次录制时参照端会话已过 TTL 导致成员会话用例录成 401，刷新 `setup_session_fixtures.rb` 后重录为 403 且两次一致）。
- 兼容测试 `crates/compat-tests/tests/roles.rs`（2 个测试分别覆盖列表 23 用例、详情 9 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2h. 分类详情与版本读取（第八批）

### 已实现

- `GET /api/v3/categories/{id}`：
  - 复刻 `CategoriesAPI`：先查找分类再 `authorize_in_project(:view_project, project)`，无项目查看权限与不存在一律 404（成员/分享/无权限/成员会话对夹具分类均为 404；管理员读取项目 1、2 的分类 200；未认证 401、无效令牌 401 invalid_token、过期会话 401 plain；未知/非法 ID 404）。
  - 输出 `_type:Category,id,name,_links.self(href,title=name),project(href,title=项目名)`；无默认负责人时省略 `defaultAssignee` 链接。
  - 限制：夹具分类 `assigned_to_id` 均为空，`defaultAssignee` 链接未实测（代码按用户档案姓名格式输出）。
- `GET /api/v3/versions`（无分页集合）：
  - 可见范围复刻 `Version.visible` 的主要路径：项目需活跃且（管理员，或用户在该项目有 `view_work_packages`/`manage_versions` 角色权限，或公共项目内置角色具备该权限）或版本 `sharing='system'`；夹具中管理员看到 3 个版本（id 3、2、1，默认 `id DESC`），成员/分享/无权限用户为空集合。
  - 无分页集合字段 `_type,total,count,_embedded.elements,_links`，忽略 `offset`/`pageSize`；self 链接带规范化 `filters` 及可选 `sortBy`；当用户在任意项目有 `manage_versions` 时追加 `createVersionImmediately` 与 `createVersion` 链接（管理员有、成员无）。
  - 过滤（实现子集）：`status`（`=`/`!`，open/locked/closed）、`sharing`（`=`/`!`，none/descendants/hierarchy/tree/system）、`name`（`=`/`!`/`~`/`!~`，对 `LOWER(name)` 等值或 LIKE 包含）。错误文案与查询规范化同前批：未知过滤器 → `Filters Bogus filter does not exist.`，filters/sortBy 格式错误 → 对应 malformed 文案。
  - 排序（实现子集）：`id`、`name` 的 asc/desc（VersionQuery DefaultOrder），未知排序键 → `Orders Bogus does not exist.`。
  - 元素字段顺序：`_type,id,name,description(format=plain,raw,html),startDate,endDate,status,sharing,createdAt,updatedAt,_links`；列表元素不嵌入 `definingProject`；链接顺序 `self,schema,update?,updateImmediately?,delete?,availableInProjects,definingProject`，其中 update/updateImmediately/delete 仅在项目 `manage_versions` 时输出（夹具管理员有、成员无）。
- `GET /api/v3/versions/{id}`：
  - `Version.visible.find` 语义（不可见与不存在均 404；成员/分享/无权限/成员会话 404，匿名/无效令牌/过期会话 401）。
  - 详情在最前嵌入 `_embedded.definingProject`，内容与项目列表元素（不嵌入 ProjectStatus）逐字节一致；复用项目表示器生成。
  - 限制：`shared_via_work_packages`（通过可见工作包引用的共享版本）未实现；非空 `plain` 描述 HTML 渲染未验证（夹具版本描述均为空）；项目不可见时 `definingProject` 的 undisclosed URN 形态未实现；版本日期为空、非 open 状态、非 none 共享的夹具样本不存在，相关分支未实测。

### 录制与验证

- 脚本 `tools/reference/record_cat_versions.py`；录制 `evidence/T04/reference/cat_versions_run1/2` 共 43 用例（分类 12、版本列表 20、版本详情 11），两次一致。
- 兼容测试 `crates/compat-tests/tests/cat_versions.rs`（3 个测试覆盖 43 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2i. Wiki 页面详情与新闻读取（第九批）

### 已实现

- `GET /api/v3/wiki_pages/{id}`（API 无列表端点）：
  - 可见范围复刻 `WikiPage.visible` 的 `Project.allowed_to(user, :view_wiki_pages)`：项目活跃且（管理员，或成员角色具备 `view_wiki_pages`，或公共项目对应内置角色具备该权限）；夹具中管理员读取页面 1、2、3 成功，成员/分享/无权限/成员会话 404，未知/非法 ID 404，匿名/无效令牌/过期会话 401。
  - 顶层顺序 `_embedded,_type,id,title,_links`；`_embedded.attachments` 为 `AttachmentCollectionRepresenter` 形态（`_type:Collection,total,count,_embedded.elements,_links.self`，夹具 0 个附件），`_embedded.project` 复用项目列表元素表示（不嵌入 `_embedded.status`），与项目列表元素逐字节一致。
  - 链接顺序 `attachments,addAttachment?,self,project`；`self` 无 title（title_getter 返回空）；`addAttachment` 在具备编辑 wiki 权限（管理员）时输出。
  - 限制：`prepareAttachment` 在原版开启 direct uploads 时才会出现，本次参照配置未开启故未实现；非空附件元素未渲染（只统计 total，夹具为空）；重定向/已删除页面等边角未覆盖。
- `GET /api/v3/news`（分页集合，`OffsetPaginatedCollection`，self_path `/api/v3/news`）：
  - 可见范围复刻 `News.visible` 的 `Project.allowed_to(user, :view_news)`（活跃项目、管理员/成员角色/公共内置角色）；夹具管理员 2 条（id 2、1，默认 `id DESC`），成员/分享/无权限为空集合；匿名/无效令牌/过期会话 401，成员会话为空集合。
  - 分页/链接完全复用偏移分页（`_type,total,count,pageSize,offset,_embedded,_links`，self/jumpTo/changeSize/previousByOffset/nextByOffset；无 representations）；`pageSize=0`、`offset=abc` 等边界与列表接口一致。
  - 过滤（实现子集）：`project`（`=`/`!`，项目 ID 列表，链接规范化为 `project`）；未知过滤 → `Filters Bogus filter does not exist.`，filters/sortBy 格式错误 → malformed 文案。
  - 排序（实现子集）：`id`、`createdAt`、`updatedAt` 的 asc/desc，规范化 sortBy 回写链接；未知键 → `Orders Bogus does not exist.`。
  - 元素字段顺序 `_type,id,title,summary,description{format:markdown,raw,html},createdAt,updatedAt,_links`；列表元素不嵌入 project/author；链接顺序 `self,author,updateImmediately?,delete?,project`，update/delete 仅在 `manage_news` 时输出（夹具管理员有）。
- `GET /api/v3/news/{id}`：
  - `News.visible.find` 语义（成员/分享/无权限/成员会话 404，未知/非法 ID 404，匿名/无效令牌/过期会话 401）。
  - 详情顶层顺序 `_embedded{project,author},_type,id,title,summary,description,createdAt,updatedAt,_links`；`_embedded.project` 与项目列表元素一致，`_embedded.author` 为按当前用户视角生成的 UserRepresenter（夹具中与 `GET /api/v3/users/4` 管理员自查看响应逐字节一致）。
  - 描述 Markdown 使用现有纯段落渲染（夹具两条新闻均为单段落，与录制一致）。
  - 限制：复杂 Markdown（链接/列表/强调/附件等）未移植；`manage_news` 仅管理员路径实测；hidden/锁定项目等边角未覆盖。

### 录制与验证

- 脚本 `tools/reference/record_wiki_news.py`；录制 `evidence/T04/reference/wiki_news_run1/2` 共 43 用例（Wiki 12、新闻列表 20、新闻详情 11），两次一致。
- 兼容测试 `crates/compat-tests/tests/wiki_news.rs`（3 个测试覆盖 43 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2j. 成员关系读取（第十批）

### 已实现

- `GET /api/v3/memberships`（偏移分页集合）：
  - 范围复刻 `MembershipsAPI` index + `MemberQuery`：`Member.visible(current_user)` 且强制 `entity_type IS NULL AND entity_id IS NULL`（排除工作包分享实体成员行）；管理员可见全部普通成员（夹具 11 条，id DESC，实体成员 id 5 不在集合中）；成员/分享/无权限/成员会话为空集合（夹具无 view_members 权限项目）；匿名/无效令牌/过期会话 401。
  - 分页/链接复用偏移分页（`_type,total,count,pageSize,offset,_embedded,_links`，self/jumpTo/changeSize/previousByOffset/nextByOffset，无 representations）。
  - 过滤（实现子集）：`project`（`=`/`!`，项目 ID 列表）、`principal`（`=`/`!`，用户 ID 列表，作用于 `members.user_id`）；规范化 filters 回写链接。未知过滤 → `Filters Bogus filter does not exist.`，filters/sortBy 格式错误 → malformed 文案。
  - 排序（实现子集）：`id`、`createdAt`、`updatedAt` 的 asc/desc，规范化 sortBy 回写链接；未知键 → `Orders Bogus does not exist.`。
  - 元素字段顺序 `_type,id,createdAt,updatedAt,_links`，列表元素不嵌入 project/principal/roles；链接顺序 `self(href,title=principal 姓名),schema,update?,updateImmediately?,project,principal,roles[]`，update/updateImmediately 仅在项目 `manage_members` 时输出。
- `GET /api/v3/memberships/{id}`：
  - 复刻 show：`MemberQuery.new(user).results.find(id)`；管理员可读任意成员行（含实体成员 id 5，返回 200），非管理员受可见范围约束（夹具中成员/分享/无权限/成员会话 404）；未知/非法 ID 404；匿名/无效令牌/过期会话 401。
  - 顶层顺序 `_type,id,createdAt,updatedAt,_embedded,_links`；`_embedded.project` 复用项目列表元素表示（不嵌入 ProjectStatus），`_embedded.principal` 按当前用户视角生成 UserRepresenter（与用户详情规则一致），`_embedded.roles` 为最小 Role 表示列表（`_links.self` 带 title）。
  - 扩展 `project_permissions` 白名单加入 `manage_members` 以生成条件链接。
  - 限制：非管理员具备 `view_members` 的可见成员路径与 `shared_work_package_members`（通过可见工作包分享）未实现/未实测（夹具无非管理员 view_members）；Group/PlaceholderUser 主体表示器未实现（夹具成员主体均为 User）；全局成员（project_id 为空）未实测；成员过滤器仅实现 project/principal，排序仅三种键。

### 录制与验证

- 脚本 `tools/reference/record_memberships.py`；录制 `evidence/T04/reference/memberships_run1/2` 共 30 用例（列表 18、详情 12），两次一致。
- 兼容测试 `crates/compat-tests/tests/memberships.rs`（2 个测试覆盖 30 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2k. 阶段定义与项目阶段读取（第十一批）

### 已实现

- `GET /api/v3/project_phase_definitions`（偏移分页集合）：
  - 授权复刻 `authorize_in_any_project([:view_project_phases, :select_project_phases])`：以通用“任意活跃项目某项权限”仓储查询实现；夹具中管理员与普通成员（其项目角色具备该权限）200，分享/无权限用户 403，匿名/无效令牌/过期会话 401。
  - Query 无注册过滤/排序：filters 非空 → `Filters {Name} filter does not exist.`，filters/sortBy 格式错误 → malformed 文案，任意合法 sortBy 键 → `Orders {Name} does not exist.`（`id` → `Orders ID does not exist.`）；默认顺序 `position ASC, id DESC`（4 个定义）。
  - 分页/链接复用偏移分页（filters/offset/pageSize；无 representations）；`pageSize=0` 与第二页均与录制一致。
  - 元素字段顺序 `_type,id,name,startGate,startGateName,finishGate,finishGateName,createdAt,updatedAt,_links.self(href,title=name)`（gateName 为空时输出 null）。
- `GET /api/v3/project_phase_definitions/{id}`：先做任意项目权限检查（无权限用户即使 ID 不存在也 403），再按 ID 查找（管理员 1、4 成功；成员 1 成功；未知 999/非法 abc 404；匿名/无效令牌/过期会话 401）。
- `GET /api/v3/project_phases/{id}`：
  - 复刻 `Project::Phase.visible.find`：仅 `active = true` 且项目具备 `view_project_phases`（管理员/项目成员角色/公共项目内置角色）；夹具中管理员读取 1、2、4 成功，成员/分享/无权限/成员会话 404，未知/非法 ID 404，匿名/无效令牌/过期会话 401。
  - 输出 `_type,id,name,active,createdAt,updatedAt,_links{self,definition,project}`，self/definition/project title 分别取阶段名、定义名、项目名。
  - 限制：非活跃阶段、非管理员的 view_project_phases 项目授权（夹具 Phase 全在 Demo 项目且仅管理员可见）与 Project::Phase 其它作用域未实测；PhaseDefinition 过滤/排序未注册任何键。

### 录制与验证

- 脚本 `tools/reference/record_phases.py`；录制 `evidence/T04/reference/phases_run1/2` 共 38 用例（定义列表 15、定义详情 11、项目阶段 12），两次一致。
- 兼容测试 `crates/compat-tests/tests/phases.rs`（3 个测试覆盖 38 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2l. OAuth 应用详情与帮助文本读取（第十二批）

### 已实现

- `GET /api/v3/oauth_applications/{oauth_application_id}`（仅管理员）：
  - 授权复刻 `authorize_admin`：活动管理员 200；成员/分享/无权限用户与成员会话 403，匿名/无效令牌/过期会话 401；非整数 ID 返回 404，管理员查询不存在 ID 返回 404。
  - 输出字段顺序 `_type:OAuthApplication,id,name,clientId,confidential,createdAt,updatedAt,scopes,_links`；`scopes` 由 DB 字符串按空白拆分为数组；`_links` 顺序 `self(href,title=name),owner?,integration?,redirectUri[]`，`redirectUri` 按换行拆分后输出 `[{href}]`。
  - `owner` 链接：owner_type 为 User 且实际账户类型为 SystemUser 时 title 为 `System`，普通用户按 user_format 生成姓名（夹具为 SystemUser id 1）；`clientSecret` 在 `plaintext_secret` 为空时省略（创建后读取符合原版）。
  - 限制：`integration`（Storages::Storage 集成链接）未实现（夹具 integration 为空）；Group 等其他所有者类型未实现；非 SystemUser 所有者与多行 redirectUri/非空 scopes 未录制实测。
- `GET /api/v3/help_texts`（无分页集合，`HelpTextCollectionRepresenter`）：
  - 任意已登录用户输出 `_type:Collection,total,count,_embedded.elements,_links.self`（self 无查询串）；夹具无帮助文本记录故元素为空；匿名/无效令牌/过期会话 401，成员会话 200。
  - 可见性 SQL：管理员全部，非管理员排除 `custom_field_%`（自定义字段可见性规则未实现，夹具无帮助文本且无自定义字段）。
  - 限制：非空集合的 HelpTextRepresenter 输出（`attribute/attributeFieldName/caption/scope/helpText`、editText/attachments/prepareAttachment/addAttachment 链接与 Markdown 渲染）未与原版录制对照，当前为最小实现（仅 self 链接、纯段落 Markdown），待有夹具样本后补齐。
- `GET /api/v3/help_texts/{id}`：先鉴权后按可见范围查找（夹具中任意 ID/非法 ID 均 404；匿名/无效令牌/过期会话 401；成员会话 404）。

### 录制与验证

- 脚本 `tools/reference/record_oauth_help.py`；录制 `evidence/T04/reference/oauth_help_run1/2` 共 26 用例（OAuth 应用 10、帮助文本列表 8、帮助文本详情 8），两次一致。
- 兼容测试 `crates/compat-tests/tests/oauth_help.rs`（3 个测试覆盖 26 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2m. 关系列表读取（第十三批）

### 已实现

- `GET /api/v3/relations`（偏移分页集合）：
  - 可见性复刻 `Relation.visible`：`from` 与 `to` 工作包均须对当前用户可见（项目活跃、启用 `work_package_tracking` 模块且具备 `view_work_packages` 权限）；夹具中管理员 8 条（id DESC），成员/分享/无权限/成员会话为空集合；匿名/无效令牌/过期会话 401。
  - 分页/链接复用偏移分页（`_type,total,count,pageSize,offset,_embedded,_links`，无 representations）。
  - 过滤（实现子集）：`involved`（`=`/`!`，任一侧工作包）、`from`（`from_id IN/NOT IN`）、`to`（`to_id IN/NOT IN`）、`type`（`=`/`!`，经 `Relation.canonical_type` 规范化，如 `precedes`→`follows`、`relates` 保留）；规范化 filters 回写链接。未知过滤 → `Filters Bogus filter does not exist.`，filters/sortBy 格式错误 → malformed 文案。
  - 排序（实现子集）：`id`、`from`、`to`、`type` 的 asc/desc，规范化 sortBy 回写链接；未知键 → `Orders Bogus does not exist.`。
  - 元素字段顺序 `_type,id,name,type,reverseType,lag?,description,_links`：`lag` 仅在 follows/precedes 输出（空值输出 null），`description` 恒输出（可为 null）；`name` 为 relation_type 对应英文标签；`reverseType` 为反向类型映射；链接顺序 `self(仅 href),updateImmediately?,delete?,from,to`，其中 `delete` 的序列化顺序为 `href,method,title("Remove relation")`，`updateImmediately/delete` 仅在 `from` 工作包所属项目具备 `manage_work_package_relations` 时输出。
  - 扩展 `project_permissions` 白名单加入 `manage_work_package_relations`；修复 relations.from_id/to_id 为 int4 的 sqlx 解码问题（查询中显式转 bigint）。
  - 限制：`GET /api/v3/relations/{id}` 尚未实现（需嵌入完整 WorkPackageRepresenter，随工作包读取一并补齐）；排序键 `involved` 未实现（会返回 Orders 不存在，原版支持）；关系类型为其它类型时的标签/反向类型（blocks/duplicates/includes/requires 等）未在夹具录制中逐一验证；`type` 非法值/非法操作符的本地化错误文案未逐字对照。

### 录制与验证

- 脚本 `tools/reference/record_relations.py`；录制 `evidence/T04/reference/relations_run1/2` 共 23 用例，两次一致。
- 兼容测试 `crates/compat-tests/tests/relations.rs`（2 个测试覆盖 23 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2n. 标签读取（第十四批）

### 已实现

- `GET /api/v3/labels`（偏移分页集合）：
  - 授权复刻 `authorize_in_any_work_package(:view_work_packages)`：复用现有 `user_has_view_work_package`（含工作包分享实体路径）；夹具中管理员/成员/分享用户/成员会话 200，无权限用户 403，匿名/无效令牌/过期会话 401。
  - 默认顺序复刻 LabelQuery：`LOWER(name) ASC, id DESC`（夹具 5 个标签：Marketing、Security、Speakers、UX、Website）；分页/链接复用偏移分页（self/jumpTo/changeSize/previousByOffset/nextByOffset）。
  - Query 未注册过滤/排序：filters 非空 → `Filters {Name} filter does not exist.`，filters/sortBy 格式错误 → malformed 文案，任意合法 sortBy 键（含 `id`）→ `Orders ID/Bogus does not exist.`。
  - 元素字段顺序 `_type:Label,id,name,createdAt,updatedAt,_links.self(href,title=name)`。
- `GET /api/v3/labels/{id}`：先做任一工作包查看权限检查（分享用户 200、无权限 403），再按 ID 查找（未知 999/非法 abc 404）；成员/成员会话 200；匿名/无效令牌/过期会话 401。
  - 限制：夹具标签无特殊边角（作者字段不在 LabelRepresenter 输出中）；无权限用户对非法/缺失 ID 的 403 先于 404 顺序仅按现有实现处理，未单独录制；标签过滤/排序原版本即未注册任何键。

### 录制与验证

- 脚本 `tools/reference/record_labels.py`；录制 `evidence/T04/reference/labels_run1/2` 共 25 用例（列表 15、详情 10），两次一致。
- 兼容测试 `crates/compat-tests/tests/labels.rs`（2 个测试覆盖 25 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2o. 主体列表/详情与 StringObjects（第十五批）

### 已实现

- `GET /api/v3/principals`（偏移分页集合）：
  - 范围复刻 `PrincipalQuery.default_scope` 的 User 路径（`Principal.visible.not_builtin`）：管理员 15 个未删除 User；普通成员 9 个（可见项目成员/自己/同组成员）；分享用户与无权限用户按同一可见性谓词（无权限用户仅自己）；匿名/无效令牌/过期会话 401。
  - 元素复用 `UserRepresenter` 按当前用户视角输出（管理员全字段、成员看他人 5 字段+showUser、自己/分享视角一致），已与录制逐字节核对。
  - 分页/链接复用偏移分页；排序实现 `name` 的 asc/desc（复刻 `ordered_by_name` 的 `LOWER(concat_ws(' ', firstname, lastname))` 并按 user_format 规则，尾部追加 `id DESC`），规范化 sortBy 回写链接；未知键（含 `id`）→ `Orders ID/Bogus does not exist.`；sortBy 格式错误 → malformed 文案。
  - 过滤：本批未实现任何 PrincipalQuery 过滤器（type/name/status/member 等）；夹具仅录制空 filters、未知过滤器 `Filters Bogus filter does not exist.` 与格式错误，非空合法 filters 会返回未知过滤错误（限制，待后续补齐）。
- `GET /api/v3/principals/{id}`：复用用户详情可见性与表示规则（管理员/成员/自己/分享视角）；不可见与未知/非法 ID 404；未认证类 401。
  - 限制：Group、PlaceholderUser 等非 User 主体类型未纳入（夹具无此类主体）；PrincipalQuery 的已注册过滤器未实现；非 `firstname_lastname` user_format 下的 name 排序未在夹具验证。
- `GET /api/v3/string_objects`：
  - 必须认证（匿名/无效令牌/过期会话 401）；携带 `value` 参数恒返回 410 Gone，响应头 HAL+JSON error cache-control/service-desc/CSP 与 `"410"` 文本体；缺少 `value` 返回 400 BadRequest `Bad request: value is missing`（domain 新增 `ApiErrorKind::BadRequest` 及对应 errorIdentifier）。

### 录制与验证

- 脚本 `tools/reference/record_principals_string_objects.py`；录制 `evidence/T04/reference/principals_so_run1/2` 共 35 用例（principals 列表 17、详情 12、string_objects 6），两次一致。
- 兼容测试 `crates/compat-tests/tests/principals_string_objects.rs`（3 个测试覆盖 35 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2p. 工作包详情读取（第十六批）

### 已实现

- `GET /api/v3/work_packages/{id}`（仅管理员成功路径已逐字节对照；其他角色仅验证拒绝/404）：
  - 可见性：工作包所在项目活跃、启用 `work_package_tracking` 且具备 `view_work_packages`；不可见/未知/非法 ID 返回原版工作包专用 404 文案 `The work package you are looking for cannot be found or has been deleted.`（domain 新增 `ApiError::not_found_with`）；匿名/无效令牌/过期会话 401。
  - 顶层字段顺序：`derivedStartDate?,derivedDueDate?,hasProjectAttributes,spentTime?,laborCosts?,_embedded,_type,id,displayId,lockVersion,subject,description,scheduleManually,date?,startDate?,dueDate?,estimatedTime,derivedEstimatedTime,remainingTime?,derivedRemainingTime,duration?,ignoreNonWorkingDays,percentageDone,derivedPercentageDone,createdAt,updatedAt,position?,storyPoints?,_links`。
    - 里程碑输出 `date`（取 due_date）并省略 startDate/dueDate/derivedStartDate/derivedDueDate/duration/addChild；非里程碑相反；
    - 项目启用 `costs` 模块时输出 `spentTime:PT0S`、`laborCosts:0.00 €` 及 `logTime/timeEntries/showCosts` 链接；启用 `backlogs` 时输出 `position/storyPoints` 与 `sprint/backlogBucket` 链接；
    - 时长字符串（estimatedTime/remainingTime/derived*/duration）按 ISO8601 以 24 小时/天换算（24h→`P1D`、72h→`P3D`），空值输出 null 或按原版省略 remainingTime。
  - `_embedded` 顺序：`attachments,relations,type,priority,project,status,author,assignee,targetVersions,observedInVersions,labels,customActions`；附件为空集合（`total` 取实际计数），关系复用 RelationRepresenter（按 id 升序、含 update/delete 条件链接），type/priority/project/status/author/assignee 复用既有表示器，targetVersions/observedInVersions 复用 VersionRepresenter（无嵌入 definingProject），labels 复用 LabelRepresenter。
  - `_links` 共 50+ 项，顺序与字段顺序严格复刻：`attachments,addAttachment,update,schema,updateImmediately,delete,move,copy,pdf,exportPdf,generate_pdf,atom,markdown,availableRelationCandidates,configureForm,activities,availableWatchers,relations,watchers,addWatcher,removeWatcher,addRelation,[addChild],changeParent,addComment,previewMarkup,category,type,priority,[projectPhase],projectPhaseDefinition,status,author,responsible,assignee,targetVersions,observedInVersions,labels,[sprint,backlogBucket],[logTime,timeEntries,showCosts],github_pull_requests,meetings,fileLinks,addFileLink,self,watch,ancestors,project,parent,customActions,budget`；`move/copy/pdf/showCosts` 的链接字段顺序为 href,type,title；`addWatcher` 为 href,method,payload,templated；`projectPhase` 仅项目存在活跃阶段时输出；`projectPhaseDefinition` 按 view_project_phases 权限输出（夹具管理员有）。
  - 排查并修复：`work_package_versions.kind` 为 PostgreSQL 枚举，比较需 `kind::text`；`WorkPackageView` 补充 `hours_per_day` 配置读取；`project_permissions` 白名单加入 `view_project_phases`。
  - 限制：非管理员的成功详情（成员/分享用户对项目 3 的 WP 38/39、分享实体 WP38 等）未录制，当前条件链接按管理员全量输出，未实现非管理员权限裁剪；父工作包/子工作包/ancestors（非空形态）、语义标识符查询（如 PROJ-42）、非里程碑的派生日期计算（当前固定 null）、估算/剩余工时的非整天/分钟级格式、项目属性变体与自定义字段注入、category/responsible/budget/sprint/backlogBucket 非空链接、watcher/unwatch 状态、复杂 Markdown 描述均未实现或未验证；工作包列表接口 `GET /api/v3/work_packages` 尚未实现。

### 录制与验证

- 脚本 `tools/reference/record_work_packages.py`；录制 `evidence/T04/reference/work_packages_run1/2` 共 14 用例（管理员详情 5：里程碑 14/1/10、任务 9（costs+labels+relations+工时）、用户故事 15（backlogs+targetVersion+labels）；错误/权限 9），两次一致。
- 兼容测试 `crates/compat-tests/tests/work_packages.rs`（2 个测试覆盖 14 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2q. 用户组与占位用户读取（第十七批）

### 已实现

- `GET /api/v3/groups` 与 `GET /api/v3/groups/{id}`：
  - 授权复刻 `authorize_globally(:view_all_principals) { authorize_in_any_project([:view_members, :manage_members]) }` 的当前实现路径：管理员放行；其他用户按“任意活跃项目具备 view_members/manage_members”判断（夹具成员/分享/无权限/成员会话 403，匿名/无效令牌/过期会话 401）；详情同样先授权（非管理员 403）后查找（管理员未知/非法 ID 404）。
  - 列表复用偏移分页（total 0 空集合，offset/pageSize 生效）；filters 非空 → `Filters {Name} filter does not exist.`、filters/sortBy 格式错误 → malformed 文案、任意 sortBy 键（夹具录制 `bogus`）→ `Orders Bogus does not exist.`。
  - 限制：夹具无用户组记录，非空 Group 表示（成员/项目等字段）与 GroupQuery 过滤器（name/status 等）、NameOrder 排序均未实现/未验证；当前元素输出为最小 Group 表示（id/name/createdAt/updatedAt/self）；全局角色 view_all_principals 未单独支持。
- `GET /api/v3/placeholder_users` 与 `GET /api/v3/placeholder_users/{id}`：
  - 列表对任意已登录用户输出偏移分页空集合（夹具 0 个 PlaceholderUser），匿名/无效令牌/过期会话 401；offset/pageSize 与错误路径同 groups（空 filters、未知过滤、格式错误、未知排序、格式错误）。
  - 详情复刻 `authorize_globally(:manage_placeholder_user) { authorize_in_any_project(:manage_members) }`：管理员进入查找（未知/非法 ID 404）；成员/分享/无权限/成员会话 403；未认证类 401。
  - 限制：夹具无占位用户记录，非空 PlaceholderUser 表示与 PlaceholderUserQuery 过滤器/排序（name/status/group 等）未实现/未验证；非管理员列表可见性谓词（visible 项目/同组等）未实现（当前按 type=PlaceholderUser 全量查询，夹具为空）。

### 录制与验证

- 脚本 `tools/reference/record_groups_placeholder.py`；录制 `evidence/T04/reference/groups_placeholder_run1/2` 共 45 用例（groups 列表 14、groups 详情 8、placeholder_users 23），两次一致。
- 兼容测试 `crates/compat-tests/tests/groups_placeholder.rs`（3 个测试覆盖 45 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2r. 工作包详情非管理员访问与权限裁剪（第十八批）

### 已实现

- `GET /api/v3/work_packages/{id}` 扩展：
  - 可见性：在项目级 `view_work_packages` 之外加入工作包级共享成员路径（`members.entity_type='WorkPackage'` 且角色含 `view_work_packages`，项目活跃且启用 `work_package_tracking`）；共享用户可读 WP38、读 WP39 返回 404；无权限/匿名/无效令牌/过期会话保持 404/401 语义。
  - 权限解析：`project_permissions` 白名单扩展为工作包表示器所需权限并按项目启用模块过滤（work_package_tracking/news/wiki/repository；顶层权限如 view_project_phases/manage_versions 不受模块过滤）；新增 `work_package_permissions` 合并项目角色与工作包级角色权限（共享角色 8 的 export_work_packages/view_work_packages）；新增任意项目 `view_meetings` 判断（管理员按启用 meetings 模块的项目、成员按角色权限、公开项目按内置非成员角色）。
  - 条件链接裁剪：update/updateImmediately（UpdateContract 允许条件：edit_work_packages/assign_versions/change_work_package_status/manage_subtasks/move_work_packages）、delete、move、copy/addChild、pdf/exportPdf/generate_pdf/atom（工作包级 export_work_packages）、configureForm（管理员；全局类型变体）、addAttachment（edit_work_packages/add_work_package_attachments）、availableWatchers/addWatcher/removeWatcher/watchers（项目级 watcher 权限）、addRelation（工作包级 manage_work_package_relations）、changeParent（manage_subtasks）、addComment（工作包级 add_work_package_comments）、projectPhaseDefinition（view_project_phases）、meetings（任意项目 view_meetings）、fileLinks/addFileLink（view/manage_file_links）、watch payload 使用当前查看者；空负责人链接输出 `{"href": null}`（负责人嵌入仍省略）。
  - 非管理员视角嵌入 project/author 复用既有项目详情与用户表示器裁剪（Reader 成员与共享用户）。
  - 限制：revisions 链接（repository 模块 view_changesets）尚未实现；watch/unwatch 未判断当前用户是否已监听（夹具无监听者）；configureForm 仅按管理员/全局类型变体实现，项目自有类型变体与 manage_project_variants 未实现；自定义字段、父子/ancestors 非空、派生日期/工时、工作包列表/表单/关系详情仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_work_packages_access.py`；录制 `evidence/T04/reference/work_packages_access_run1/2` 共 14 用例（WP38/39 管理员/成员/共享/无权限/会话/匿名/无效令牌/过期），两次一致。
- 兼容测试 `crates/compat-tests/tests/work_packages_access.rs`（2 个测试覆盖 14 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2s. 关系详情读取与工作包嵌入（第十九批）

### 已实现

- `GET /api/v3/relations/{id}`：
  - 可见性复刻 `Relation.visible`：from/to 两个工作包均对当前用户可见（含项目角色与工作包共享路径）才返回详情；非管理员（成员/分享/无权限）、未知或非法 ID 返回通用 404「The requested resource could not be found.」；匿名/无效令牌/过期会话 401。
  - 表示器复刻 `RelationRepresenter`（embed_links）：`_type/id/name/type/reverseType/lag（follows/precedes 才输出）/description/_embedded{from,to}/_links{self,updateImmediately(manage_work_package_relations 条件),delete(同条件, title Remove relation),from,to}`；updateImmediately/delete 管理权限改按工作包级权限（项目角色或工作包共享角色）判断。
  - 嵌入 from/to 复用工作包详情表示器但省略 `_embedded`，与独立详情去掉 `_embedded` 后逐字节一致；为支撑该样本同时补齐：
    - 工作包 `children` 链接（对当前用户可见的直接子工作包，无子项时省略，按 id 升序）。
    - 工作包 `derivedStartDate`/`derivedDueDate`（对非里程碑按 work_package_hierarchies 后代工作包的 start_date/due_date 取 LEAST/MIN 与 GREATEST/MAX；无后代时为 null）。
  - 限制：夹具关系全部位于项目 1/2 且仅管理员可见，非管理员成功详情未录制/验证；详情仅覆盖 follows 类型（其他类型详情标签与 lag 规则沿用列表实现，未逐类型录制）；`children` 顺序按 id 升序（closure_tree 默认顺序未单独验证）；`ancestors`/非空 `parent`、语义标识符等仍按既有工作包限制未实现。

### 录制与验证

- 脚本 `tools/reference/record_relations_detail.py`；录制 `evidence/T04/reference/relations_detail_run1/2` 共 13 用例（管理员 3 个关系详情 + 10 个权限/缺失/非法/会话/匿名用例），两次一致。
- 兼容测试 `crates/compat-tests/tests/relations_detail.rs`（2 个测试覆盖 13 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2t. 工作包关系重定向与监听者集合（第二十批）

### 已实现

- `GET /api/v3/work_packages/{id}/relations`：
  - 复刻 WorkPackageRelationsAPI GET：先按工作包可见性（含成员/共享路径）查找，不可见/缺失/非法 ID 返回工作包专用 404 文案，未认证 401；成功后返回 308 Permanent Redirect，`Location: /api/v3/relations?filters=[{"involved":{"operator":"=","values":["<id>"]}}]`（URL 编码），`Content-Type: text/plain`，正文 `The requested resource is deprecated and permanently moved to <location>`，no-cache 与公共安全/服务描述头。
- `GET /api/v3/work_packages/{id}/watchers`：
  - 先做工作包可见性检查（不可见/缺失/非法 ID → 工作包专用 404），再按项目级 `view_work_package_watchers` 授权（可见但无权限的成员/共享用户 → 403 MissingPermission；匿名/无效令牌/过期会话 401）。
  - 返回未分页用户集合：`_type=Collection, total, count, _embedded.elements, _links.self`；实现查询 `watchers.watchable_type='WorkPackage'` 且用户 `status<>3` 的监听者并按查看者视角构建 User 表示。夹具无 WorkPackage 监听者记录，当前录制均为空集合。
  - 限制：监听者非空用户元素表示、POST/DELETE watcher、available_watchers 端点未实现/未验证；relations 子资源仅 GET 重定向，POST 创建关系未实现。

### 录制与验证

- 脚本 `tools/reference/record_work_packages_subresources.py`（禁用自动跟随重定向以保留原始 308；KEEP_HEADERS 含 location）；录制 `evidence/T04/reference/work_packages_subresources_run1/2` 共 28 用例（relations 14、watchers 14），两次一致。
- 兼容测试 `crates/compat-tests/tests/work_packages_subresources.rs`（2 个测试覆盖 28 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2u. 工作包附件集合（第二十一批）

### 已实现

- `GET /api/v3/work_packages/{id}/attachments`：
  - 工作包可见性检查（项目成员与工作包共享路径均可访问），不可见/缺失/非法 ID 返回工作包专用 404，匿名/无效令牌/过期会话 401。
  - 返回未分页集合 `_type=Collection, total, count, _embedded.elements, _links.self`，self 链接为 `/api/v3/work_packages/{id}/attachments`；total 复用 `count_attachments_for("WorkPackage", id)`。
  - 限制：夹具中无 WorkPackage 附件（附件仅挂在 Grids::Grid 上），录制均为空集合；非空附件元素表示（AttachmentRepresenter 字段/链接/下载）、POST 上传与 prepare 端点未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_work_packages_attachments.py`；录制 `evidence/T04/reference/work_packages_attachments_run1/2` 共 14 用例（可见空集合 6 + 权限/缺失/非法/会话/匿名 8），两次一致。
- 兼容测试 `crates/compat-tests/tests/work_packages_attachments.rs`（2 个测试覆盖 14 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2v. 工作包可添加监听者（第二十二批）

### 已实现

- `GET /api/v3/work_packages/{id}/available_watchers`：
  - 先做工作包可见性检查（不可见/缺失/非法 ID → 工作包专用 404，匿名/无效令牌/过期会话 401），再按项目级 `add_work_package_watchers` 授权（成员/共享用户无权限 → 403）。
  - 复刻 `addable_watcher_users`：未锁定 User（`type='User'` 且 `status<>3`）中，在非公开项目下拥有项目级成员角色（entity 为空）或本工作包共享成员角色且角色授予 `view_work_packages` 的用户，排除已监听该工作包的用户，按 `id DESC` 排序。
  - 复用 Offset 分页用户集合（默认 pageSize=20，支持 offset/pageSize 与越界空页）；复刻上游 SqlFallbackedIndex 的链接行为：self/jumpTo/changeSize/previous/next 均指向 `/api/v3/users?filters=[]...`（带编码后的空 filters 与分页参数）。
  - 限制：available_watchers 的 UserQuery filters/sortBy 参数解析未实现（当前仅处理 offset/pageSize）；所有夹具项目均为非公开，公开项目分支（内置非成员角色）已按规则写入但未录制；排除已监听者的路径因夹具无 WorkPackage 监听者未实际触发。

### 录制与验证

- 脚本 `tools/reference/record_work_packages_available_watchers.py`；录制 `evidence/T04/reference/work_packages_available_watchers_run1/2` 共 17 用例（管理员成功 7（含 pageSize/offset/越界）+ 权限/缺失/非法/会话/匿名 10），两次一致。
- 兼容测试 `crates/compat-tests/tests/work_packages_available_watchers.rs`（2 个测试覆盖 17 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2w. 工作包活动流（第二十三批）

### 已实现

- `GET /api/v3/work_packages/{id}/activities`：
  - 工作包可见性检查（项目成员与共享成员路径），不可见/缺失/非法 ID 返回工作包专用 404，匿名/无效令牌/过期会话 401。
  - 未分页集合 `_type=Collection, total, count, _embedded.elements, _links.self`；日志按 version/id 升序，受限日志（restricted=true）仅对具备 view_internal_comments 的查看者可见。
  - 元素字段顺序与 `ActivityRepresenter` 一致：`details, _type, id, comment, version, internal, createdAt, updatedAt, _links`；`_type` 在无备注且有详情时为 `Activity`，否则 `Activity::Comment`；链接为 attachments、addAttachment（按日志可编辑权限：项目 edit_work_package_comments 或自身的 edit_own_work_package_comments）、self、workPackage、user、update、emojiReactions（按参考实际行为，update 对所有可访问登录用户输出）。
  - 详情格式化：会议 cause（meeting_agenda_item_added）优先，输出 `Added to meeting <标题> – <MM/DD/YYYY hh:mm AM/PM>`，HTML 带 `<a href="/meetings/{id}#meeting-agenda-item-{agenda_id}">`；随后按 work_package_journals 列顺序比较前一日志快照输出字段：Type、Project、Subject、Description（非空，diff 链接）、Finish date、Status、Assignee、Priority、Author、% Complete、Work（小时制）、Start date、Parent、Scheduling mode（set to Automatic/Manual）、Duration（1 day / N days）、Working days（working days only / include non-working days）、Remaining work；最后输出 Labels（label_journals 按 label_id 升序名称）。
  - 日期按 MM/DD/YYYY、时长按小时制（Nh）、百分比 %、HTML 实体转义；project/parent/user 名称按查看者可见性与 user_format 解析。
  - 限制：仅覆盖夹具中的初始日志与会议议程新增 cause；中间变更日志（changed from/to 旧值）、非空备注/重试备注（retracted）、Description changed/deleted 文案、story_points、target_versions、custom fields、attachments/file_links、project phases、participants 等详情字段、其他 cause 类型及隐藏/取消/模板会议、非 UTC 时区与非默认 date/time_format、公开项目可见性等未实现/未录制。

### 录制与验证

- 脚本 `tools/reference/record_work_packages_activities.py`；录制 `evidence/T04/reference/work_packages_activities_run1/2` 共 17 用例（管理员成功 7：WP1/2/9/11/12/14/38，成员/共享/成员会话 3，权限/缺失/非法/会话/匿名 7），两次一致。
- 兼容测试 `crates/compat-tests/tests/work_packages_activities.rs`（2 个测试覆盖 17 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2x. 单个活动详情与非空父子/祖先链接（第二十四批）

### 已实现

- `GET /api/v3/activities/{id}`：
  - 鉴权与通用 404 语义（`The requested resource could not be found.`）：未知/非法 ID、非 WorkPackage 日志、不可见工作包日志、受限日志（无 view_internal_comments）以及会议 cause 日志（meeting_agenda_item_added/removed/moved/discussed/outcome_recorded）均返回通用 404；匿名/无效令牌/过期会话 401。
  - 复用工作包活动详情格式化与可添加附件链接判断；响应增加 `_embedded{attachments, workPackage, emojiReactions}`（顺序与字段同上游）：attachments/emojiReactions 为空集合，workPackage 为省略 `_embedded` 的权限裁剪工作包表示（与独立工作包详情去掉 `_embedded` 一致）。
  - 元素字段顺序：`details, _embedded, _type, id, comment, version, internal, createdAt, updatedAt, _links`；顶层链接与活动列表元素一致（含 addAttachment 条件与 update）。
- 工作包详情补齐非空 `parent` 与 `ancestors` 链接：
  - `parent` 为可见直接父工作包时输出 `{href,title,displayId}`，否则 `{href:null}`；`ancestors` 输出当前用户可见的祖先链（按层级表 generations 降序、id 升序，即根到父），元素为 `{href,title,displayId}`。
  - 限制：单活动仅支持 WorkPackage 日志（News/Meeting/Wiki 等日志返回 404）；attachments/emojiReactions 非空元素与非空备注未实现；变更类日志受上一批活动限制；多级祖先链顺序/上级不可见占位仅按规则实现未单独录制。

### 录制与验证

- 脚本 `tools/reference/record_activity_detail.py`；录制 `evidence/T04/reference/activity_detail_run1/2` 共 18 用例（管理员成功 7 + 成员/共享/成员会话 3 + 会议 cause/不可见/缺失/非法/匿名/无效/过期 8），两次一致。
- 兼容测试 `crates/compat-tests/tests/activity_detail.rs`（2 个测试覆盖 18 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2y. 工作包可指派人员（第二十五批）

### 已实现

- `GET /api/v3/work_packages/{id}/available_assignees`：
  - 先做工作包可见性检查（项目成员与共享成员路径，不可见/缺失/非法 ID → 工作包专用 404，匿名/无效令牌/过期会话 401），再按工作包级权限 `edit_work_packages` 授权（成员/共享用户无权限 → 403）。
  - 复刻 `Principal.possible_assignee(work_package)` 的用户路径：未锁定 User（`type='User'` 且 `status<>3`）中，在项目级成员关系或本工作包实体成员关系中拥有授予 `work_package_assigned` 权限角色的用户，按 id 升序输出（去重）。
  - 返回未分页用户集合（`_type=Collection, total, count, _embedded.elements, _links.self`），self 链接复刻上游为 `/api/v3/principals?filters=[]`（URL 编码），元素按查看者视角复用 UserRepresenter 字段裁剪。
  - 限制：夹具中每个工作包最多 1 个可指派用户（WP14/11 为 admin；WP38/39 为 0），多用户排序与分页未验证；Group/PlaceholderUser 主体未实现；query 的 filters/sort 参数未实现；项目级 `/workspaces/{id}/available_assignees` 未实现。

### 录制与验证

- 脚本 `tools/reference/record_available_assignees.py`；录制 `evidence/T04/reference/available_assignees_run1/2` 共 14 用例（管理员成功 4 + 权限/缺失/非法/会话/匿名 10），两次一致。
- 兼容测试 `crates/compat-tests/tests/available_assignees.rs`（2 个测试覆盖 14 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2z. 用户偏好读取与 my_preferences 重定向（第二十六批）

### 已实现

- `GET /api/v3/users/{id}/preferences`（兼容路径 `/api/v3/users/me/preferences`）：
  - 目标用户按 User.visible 范围解析（`me` 解析为当前登录用户）；不可见/缺失/非法 ID 返回通用 404；可见但非本人且非管理员返回 403 MissingPermission；本人或管理员返回 200；匿名/无效令牌/过期会话 401（过期会话为 plain unauthorized）。
  - 响应字段顺序与 UserPreferenceRepresenter 一致：`_type="UserPreferences", timeZone, dateFormat, timeFormat, disableKeyboardShortcuts, requireDoubleClickForInlineEdit, warnOnLeavingUnsaved, commentSortDescending, autoHidePopups, dailyReminders, immediateReminders, pauseReminders, workdays, notifications, _links`；默认 timeZone 取用户设置/实例 user_default_timezone/Etc/UTC，dateFormat/timeFormat 缺省 null，每日提醒默认 {enabled:true, times:["08:00"]}，即时提醒默认 {mentioned:true, personalReminder:true}，pauseReminders 默认 {enabled:false}，workdays 默认 [1..5]。
  - notifications 读取 notification_settings 行（时间间隔字段输出 `P{days}D`，project 链接为 null 或 `/api/v3/projects/{id}`）；links 为 self、user（href+title 按 user_format）、updateImmediately（patch）。
  - 抽取共享 `user_preferences_hal`，供 configuration 与 preferences 端点共用。
- `GET /api/v3/my_preferences`：要求登录（匿名 401），返回 301 Permanent Redirect 到 `/api/v3/users/me/preferences`，`Content-Type: text/plain`、Location、no-cache 与公共头，正文 `This resource has been moved permanently to <url>.`。
  - 限制：夹具无 user_preferences 行且仅 admin 用户有 1 条 notification_settings，仅验证默认设置与单条通知；非管理员全局 manage_user 角色未验证；PATCH 更新（写入）未实现。

### 录制与验证

- 脚本 `tools/reference/record_user_preferences.py`（禁用自动重定向以保留原始 301）；录制 `evidence/T04/reference/user_preferences_run1/2` 共 18 用例（成功 9 + 权限/缺失/非法/会话/匿名 9），两次一致。
- 兼容测试 `crates/compat-tests/tests/user_preferences.rs`（2 个测试覆盖 18 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2aa. 项目级可指派人员（第二十七批）

### 已实现

- `GET /api/v3/workspaces/{id}/available_assignees` 与等价别名 `GET /api/v3/projects/{id}/available_assignees`：
  - 项目按项目可见性解析（支持 id 或 identifier，不可见/缺失/非法 → 通用 404；匿名/无效令牌/过期会话 401），再按项目级 `add_work_packages` 授权（成员/共享用户无权限 → 403）。
  - 复刻 `Principal.possible_assignee(project)` 的用户路径：未锁定 User（`type='User'` 且 `status<>3`）中，在项目级成员关系（entity 为空）拥有授予 `work_package_assigned` 权限角色的用户，按 id 升序输出（去重）。
  - 返回未分页用户集合（`_type=Collection, total, count, _embedded.elements, _links.self`），self 链接为 `/api/v3/principals?filters=[]`（编码形式），元素复用查看者视角 UserRepresenter。
  - 限制：夹具每项目最多 1 个可指派用户（项目 1/2 为 admin，项目 3/4 为 0），多用户排序未验证；Group/PlaceholderUser 主体与 query filters/sort 未实现。

### 录制与验证

- 脚本 `tools/reference/record_project_available_assignees.py`；录制 `evidence/T04/reference/project_available_assignees_run1/2` 共 17 用例（管理员成功 6（含 workspaces/projects 别名）+ 权限/缺失/非法/会话/匿名 11），两次一致。
- 兼容测试 `crates/compat-tests/tests/project_available_assignees.rs`（2 个测试覆盖 17 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2ab. 活动附件与表情回应子资源（第二十八批）

### 已实现

- `GET /api/v3/activities/{id}/attachments` 与 `GET /api/v3/activities/{id}/emoji_reactions`：
  - 复用单个活动的可见性判定（WorkPackage 日志存在、非会议 cause、所属工作包可见、受限日志需 view_internal_comments）；不可见/缺失/会议 cause/受限 → 通用 404，非整数 id → 400 BadRequest `Bad request: id is invalid`，匿名/无效令牌/过期会话 401。
  - 返回未分页空集合（`_type=Collection, total=0, count=0, _embedded.elements=[], _links.self`），self 链接分别为 `/api/v3/activities/{id}/attachments` 与 `/api/v3/activities/{id}/emoji_reactions`。
  - 限制：夹具中无活动附件与表情回应记录，仅覆盖空集合；非空附件元素、表情回应分组元素以及写操作（POST/PATCH/移除）未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_activity_subresources.py`；录制 `evidence/T04/reference/activity_subresources_run1/2` 共 26 用例（两个端点各 13：成功 5 + 会议 cause/不可见/缺失/非法 ID/匿名/无效/过期 8），两次一致。
- 兼容测试 `crates/compat-tests/tests/activity_subresources.rs`（2 个测试覆盖 26 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2ac. 时间条目列表（第二十九批）

### 已实现

- `GET /api/v3/time_entries`：
  - 任意已登录用户可访问（夹具时间条目为 0，所有角色均返回空分页集合）；匿名/无效令牌/过期会话 401。
  - 偏移分页（pageSize/offset 生效，默认 20/1）、空 filters 输出为 `[]`；错误路径复用现有校验：filters 语法错误 `The query parameter 'filters' is missing or malformed.`、未知过滤 `Filters <Name> filter does not exist.`、sortBy 语法错误 `The query parameter 'sortBy' is missing or malformed.`、未知排序 `Orders <Name> does not exist.`。
  - 集合 `_type="Collection"`，链接 self/jumpTo/changeSize（带 filters=[]&offset&pageSize）+ 条件 createTimeEntry/createTimeEntryImmediately（项目级 log_own_time/log_time 判定；管理员展示，成员/共享/无权限用户不展示）。
  - 限制：夹具无时间条目记录，仅覆盖空集合与分页/错误路径；非空 TimeEntry 元素表示、TimeEntryQuery 已注册过滤器与非空排序、时间条目详情/活动类型端点与写操作未实现。

### 录制与验证

- 脚本 `tools/reference/record_time_entries.py`；录制 `evidence/T04/reference/time_entries_run1/2` 共 14 用例（空集合/分页/角色 7 + 错误/鉴权 7），两次一致。
- 兼容测试 `crates/compat-tests/tests/time_entries.rs`（2 个测试覆盖 14 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2ad. 查询可用项目（第三十批）

### 已实现

- `GET /api/v3/queries/available_projects`：
  - 要求已登录（匿名/无效令牌/过期会话 401）；没有可见工作包的项目权限用户（outsider）返回 403 `You are not authorized to access this resource.`。
  - 仅返回“存在可见工作包”的项目：管理员返回全部 4 个项目（顺序 `[3, 4, 1, 2]`），成员与仅共享用户均只返回含可见工作包的项目 3（Reference P1）。
  - 响应为未分页固定集合（`_type=Collection`、`pageSize=30`、`offset=1`），忽略请求参数 `pageSize`/`offset`（`qp_admin_params` 与默认请求响应体一致）；`_links` 包含 self、jumpTo（`offset=%7Boffset%7D&pageSize=30`）、changeSize（`offset=1&pageSize=%7Bsize%7D`，模板花括号按上游 URL 编码）与 CSV/XLS representations（`/projects.csv`、`/projects.xls`，带同样 `offset=1&pageSize=30`）。
  - 集合元素复用项目详情表示器的查看者视角（`project_hal_inner(..., false)`，不嵌入项目子资源）。
  - 限制：仅覆盖夹具 4 个项目的管理员/成员/共享成员/无权限用户、分页参数忽略与会话鉴权路径；筛选/排序/自定义字段注入、`select` 投影、非管理员多项目可见性及 CSV/XLS 导出未验证。

### 录制与验证

- 脚本 `tools/reference/record_query_available_projects.py`；录制 `evidence/T04/reference/query_available_projects_run1/2` 共 10 用例（成功 6 + 权限/鉴权 4），两次一致。
- 兼容测试 `crates/compat-tests/tests/query_available_projects.rs`（2 个测试覆盖 10 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2ae. 时间条目活动详情（第三十一批）

### 已实现

- `GET /api/v3/time_entries/activities/{id}`：
  - 要求已登录（匿名/无效令牌/过期会话 401）。授权复刻 `TimeEntriesActivityAPI`：对任一工作包具备 `edit_own_time_entries`，或对任一项目具备 `log_time`/`view_time_entries`/`edit_time_entries`/`manage_project_activities` 之一（均要求项目启用 `costs` 模块）；不满足时返回通用 404（上游授权块将失败路径转为 NotFound）。
  - 仅能读取全局共享时间活动（`type='TimeEntryActivity'` 且 `project_id IS NULL`）；IssuePriority 等其他枚举类型、缺失、非整数与负数 id 均返回通用 404。
  - 响应 `_type=TimeEntriesActivity`，含 `id`、`name`、`position`、`default`、`_embedded.projects`（复用项目表示器查看者视角且 `embed_links=false`，不嵌入状态）与 `_links`（`self` 含标题，`projects` 链接为 `/api/v3/projects/{identifier}` + 项目名）；忽略查询参数。
  - 项目集合复刻 `Project.visible_with_activated_time_activity`：启用 `costs` 模块的活跃项目，按 `view_time_entries` 或工作包级 `view_own_time_entries` 授权过滤，并叠加 `time_entry_activities_projects` 激活状态（活动为 active 且无覆盖行时默认激活）。
  - 限制：夹具 `time_entry_activities_projects` 为空且仅项目 1（Demo project）启用 `costs` 模块，仅管理员成功读取（活动 1/6 覆盖默认与非默认、首尾 position）；非管理员带时间权限的成功路径、项目级激活覆盖行、多项目顺序（当前按 id 升序）与非共享活动未验证。

### 录制与验证

- 脚本 `tools/reference/record_time_entries_activity.py`；录制 `evidence/T04/reference/time_entries_activity_run1/2` 共 15 用例（管理员成功 3 + 权限/缺失/非法/类型/鉴权 12），两次一致。
- 兼容测试 `crates/compat-tests/tests/time_entries_activity.rs`（2 个测试覆盖 15 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2af. 时间条目可用项目（第三十二批）

### 已实现

- `GET /api/v3/time_entries/available_projects`：
  - 要求已登录（匿名/无效令牌/过期会话 401）；授权为对任一工作包具备 `edit_own_time_entries` 或对任一项目具备 `log_time`/`edit_time_entries`（项目需启用 `costs` 模块），不满足返回 403 `You are not authorized to access this resource.`。
  - 返回标准偏移分页项目集合（默认 `pageSize=20`、`offset=1`、`filters=[]`），支持 `pageSize`/`offset` 与 `filters` 解析；管理员返回项目 1（Demo project），`pageSize=2&offset=2` 返回空页并带 `previousByOffset`。
  - 上游客器注册时 `self_path` 默认为 `projects`，因此 `_links.self/jumpTo/changeSize` 与 CSV/XLS representations（`/projects.csv`、`/projects.xls`）均指向 `/api/v3/projects` 与 `/projects.*` 而非 `available_projects`；元素复用项目表示器查看者视角（`embed_links=false`）。
  - 项目范围复刻 `AvailableProjectsAPI`：启用 `costs` 模块的活跃项目，满足工作包级 `log_own_time`/`edit_own_time_entries` 授权或项目级 `log_time`/`edit_time_entries` 授权；以 `ProjectListFilter::TimeEntryAvailable` 叠加到现有项目查询管线。
  - 限制：夹具仅管理员在项目 1 上具备时间权限，未验证非管理员带时间权限的成功路径；项目过滤仅覆盖现有 `active`/`nameAndIdentifier` 解析与空 `filters=[]`，其他 ProjectQuery 过滤器/排序、`select` 投影与 CSV/XLS 导出字节未验证。

### 录制与验证

- 脚本 `tools/reference/record_time_entries_available_projects.py`；录制 `evidence/T04/reference/time_entries_available_projects_run1/2` 共 10 用例（管理员成功 3 + 权限/鉴权 7），两次一致。
- 兼容测试 `crates/compat-tests/tests/time_entries_available_projects.rs`（2 个测试覆盖 10 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2ag. 成员与版本可用项目集合（第三十三批）

### 已实现

- `GET /api/v3/memberships/available_projects` 与 `GET /api/v3/versions/available_projects`：
  - 要求已登录（匿名/无效令牌/过期会话 401）；分别要求对任一项目具备 `manage_members` / `manage_versions`，否则返回 403 `You are not authorized to access this resource.`。
  - 项目范围复刻 `Project.allowed_to(viewer, permission)`：`active` 项目，管理员返回全部 4 个活跃项目（默认排序 id 降序 `[4, 3, 2, 1]`）；通过 `ProjectListFilter::AllowedToProjectPermission` 复用项目分页/过滤管线。
  - 响应为标准 `ProjectCollectionRepresenter`：默认 `pageSize=20`、`offset=1`、`filters=[]`；`pageSize=2&offset=2` 返回 `[2, 1]` 与 `previousByOffset`。两端点 `_links.self/jumpTo/changeSize` 与 CSV/XLS representations 同样指向上游默认 `self_path` 的 `/api/v3/projects` 与 `/projects.*`。
  - 限制：夹具仅管理员具备这两个权限，成员/共享/无权限用户仅覆盖 403；非管理员带权限成功路径、ProjectQuery 其余过滤/排序、`select` 投影与 CSV/XLS 导出字节未验证。

### 录制与验证

- 脚本 `tools/reference/record_memberships_available_projects.py`、`tools/reference/record_versions_available_projects.py`；录制 `evidence/T04/reference/memberships_available_projects_run1/2` 与 `versions_available_projects_run1/2` 各 10 用例（管理员成功 3 + 权限/鉴权 7），两次一致。
- 兼容测试 `crates/compat-tests/tests/memberships_available_projects.rs`、`crates/compat-tests/tests/versions_available_projects.rs`（各 2 个测试覆盖 10 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2ah. 工作包可用项目（第三十四批）

### 已实现

- `GET /api/v3/work_packages/available_projects`（创建时可用项目）：
  - 要求对任一项目具备 `add_work_packages` 且项目启用 `work_package_tracking` 模块；无权限 403，匿名/无效令牌/过期会话 401。
  - 范围复刻 `WorkPackage.allowed_target_projects_on_create`（`Project.allowed_to(viewer, :add_work_packages)`）；管理员返回 4 个活跃项目（`[4, 3, 2, 1]`），支持分页与 `filters=[]`。
  - 集合 `_links.self/jumpTo/changeSize` 指向 `/api/v3/work_packages/available_projects`（上游自定义 `self_path`），CSV/XLS representations 仍指向 `/projects.*`；元素复用项目表示器查看者视角。
- `GET /api/v3/work_packages/{id}/available_projects`（编辑时可用项目）：
  - 先按工作包可见性解析（缺失/不可见/非数字 id → 404 `The work package you are looking for cannot be found or has been deleted.`），再校验该工作包的 `edit_work_packages` 权限（可见但无权限 → 403）；匿名/无效令牌/过期会话 401。
  - 范围复刻 `WorkPackage.allowed_target_projects_on_move`（`Project.allowed_to(viewer, :move_work_packages)`，需 `work_package_tracking`）；集合 self 指向 `/api/v3/work_packages/{id}/available_projects`，管理员工作包 38 与 1 均返回 4 个项目，分页正常。
  - 限制：夹具仅管理员具备 `add_work_packages`/`edit_work_packages`/`move_work_packages`，非管理员带权限成功路径与工作包级共享角色编辑成功路径未验证；ProjectQuery 其余过滤器/排序、`select` 投影与 CSV/XLS 导出字节未验证。

### 录制与验证

- 脚本 `tools/reference/record_work_packages_available_projects.py`、`tools/reference/record_work_package_available_projects.py`；录制 `work_packages_available_projects_run1/2`（10 用例：成功 3 + 权限/鉴权 7）与 `work_package_available_projects_run1/2`（12 用例：成功 3 + 工作包错误/权限/鉴权 9），两次一致。
- 兼容测试 `crates/compat-tests/tests/work_packages_available_projects.rs`、`crates/compat-tests/tests/work_package_available_projects.rs`（各 2 个测试覆盖全部用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2ai. 工作包修订集合与时间条目详情（第三十五批）

### 已实现

- `GET /api/v3/work_packages/{id}/revisions`：
  - 要求已登录（匿名/无效令牌/过期会话 401）；按工作包可见性解析（缺失/非数字 id → 404 工作包专属文案；其他项目不可见工作包/outsider → 404）；可见工作包对管理员（1/38）、成员（38）与仅共享成员（38）均返回 200。
  - 返回未分页空集合（`_type=Collection`、`total=0`、`count=0`、`_embedded.elements=[]`、`_links.self=/api/v3/work_packages/{id}/revisions`）。
  - 限制：夹具 `repositories` 与 `changesets` 均为空，仅覆盖空集合；非空 Revision 元素表示、changesets 可见性与仓库关联未实现/未验证。
- `GET /api/v3/time_entries/{id}`：
  - 要求已登录（匿名/无效令牌/过期会话 401）；夹具无时间条目，管理员/成员/共享/无权限用户及缺失、非数字、负数 id 均返回通用 404。
  - 限制：仅覆盖 404 路径；非空 TimeEntry 详情的可见性判定与表示器未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_work_packages_revisions.py`、`tools/reference/record_time_entries_detail.py`；录制 `work_packages_revisions_run1/2`（12 用例）与 `time_entries_detail_run1/2`（11 用例），共 23 用例，两次一致。
- 兼容测试 `crates/compat-tests/tests/work_packages_revisions.rs`、`crates/compat-tests/tests/time_entries_detail.rs`（各 2 个测试覆盖全部用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2aj. 可指派父项目（第三十六批）

### 已实现

- `GET /api/v3/projects/available_parent_projects`：
  - 要求已登录（匿名/无效令牌/过期会话 401）；授权为全局 `add_project` 或任一项目 `add_subprojects`/`edit_project`，不满足返回 403。
  - 项目范围复刻 `assignable_parents`：`Project.allowed_to(viewer, :add_subprojects)`，按目标工作区类型过滤可作父级的类型（`project` → project/program/portfolio、`program` → portfolio、`portfolio` → 空），并在提供 `of` 时用递归 CTE 排除自身及后代。
  - 管理员默认返回 4 个活跃项目（`[4, 3, 2, 1]`）；`of=3` 返回 `[4, 2, 1]`、`of=4` 返回 `[3, 2, 1]`；`of=999` 与非数字 `of=abc` 返回通用 404；`workspace_type=program`/`portfolio` 返回空集合；`pageSize=2&offset=2` 返回 `[2, 1]` 与 `previousByOffset`。
  - 响应为标准项目分页集合；上游默认 `self_path` 使 self/jumpTo/changeSize 指向 `/api/v3/projects`，CSV/XLS representations 指向 `/projects.*`。
  - 限制：夹具项目全为 `project` 类型且无父子层级，program/portfolio 仅验证空集合，后代排除未验证；非管理员带 `add_project`/`add_subprojects`/`edit_project` 成功路径、`of` 按 identifier、非法 `workspace_type`、ProjectQuery 其余过滤/排序、`select` 投影与 CSV/XLS 导出未验证。

### 录制与验证

- 脚本 `tools/reference/record_projects_available_parent_projects.py`；录制 `evidence/T04/reference/projects_available_parent_projects_run1/2` 共 15 用例（管理员成功 6 + `of` 错误/权限/鉴权 9），两次一致。
- 兼容测试 `crates/compat-tests/tests/projects_available_parent_projects.rs`（2 个测试覆盖 15 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2ak. 项目配置（第三十七批）

### 已实现

- `GET /api/v3/projects/{id}/configuration`：
  - 要求已登录（匿名/无效令牌/过期会话 401）；项目按 id 或 identifier 解析且遵循项目可见性：管理员任意项目、成员与仅共享成员可读取其可见项目（3）；不可见项目（成员/共享访问项目 1、outsider 访问项目 3）、缺失与非数字 id 返回通用 404。
  - 响应 `_type=Configuration`，复用全局配置字段与值，但省略 `_embedded.userPreferences`，追加 `enabledInternalComments`（读取 `projects.settings->>'enabled_internal_comments'`，夹具为 `false`）；`_links.self` 为 `/api/v3/projects/{numeric_id}/configuration`（identifier 访问也使用数字 id），`userPreferences` 指向当前用户偏好。
  - 抽取共享 `configuration_hal_from_parts` 支持全局配置（带嵌入用户偏好、self 为 `/api/v3/configuration`）与项目配置两种输出。
  - 限制：夹具 `enabled_internal_comments` 均为 false，true 值与 Enterprise 授权交互未验证；管理员访问非活跃项目、其他项目级配置覆盖项与配置字段其余限制沿用全局配置端点说明。

### 录制与验证

- 脚本 `tools/reference/record_project_configuration.py`；录制 `evidence/T04/reference/project_configuration_run1/2` 共 14 用例（可见项目成功 6 + 缺失/不可见/鉴权 8），两次一致。
- 兼容测试 `crates/compat-tests/tests/project_configuration.rs`（2 个测试覆盖 14 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2al. 项目级类型、分类与版本集合（第三十八批）

### 已实现

- `GET /api/v3/projects/{id}/types` 与 `/api/v3/workspaces/{id}/types`：
  - 按 id 或 identifier 解析可见项目，校验项目级 `view_work_packages` 或 `manage_types`（仅工作包共享角色无项目级权限 → 403）。
  - 返回项目启用类型（`project_types` 关联）：管理员项目 1 返回 3 个类型、项目 2 返回 6 个类型、项目 3/4 为空；成员在项目 3 返回空集合；self 固定为 `/api/v3/workspaces/{numeric_id}/types`；元素复用既有 Type 表示器。
- `GET /api/v3/projects/{id}/categories` 与 `/api/v3/workspaces/{id}/categories`：
  - 仅要求项目可见（无额外项目权限）：管理员项目 1/2 各返回 1 个分类，项目 3 为空；成员与仅共享成员在项目 3 返回空集合；outsider/缺失 404。
  - self 使用项目 identifier：`/api/v3/workspaces/{identifier}/categories`；元素复用 Category 表示器（含可选 defaultAssignee）。
- `GET /api/v3/projects/{id}/versions` 与 `/api/v3/workspaces/{id}/versions`：
  - 按项目可见性解析并校验 `view_work_packages` 或 `manage_versions`（共享成员 403、成员 200）；返回项目 `shared_versions` 范围（自身版本、system、tree、hierarchy/descendants 共享，按 id 降序）。
  - 管理员项目 2 返回 3 个版本（[3,2,1]，含 update/delete 与 createVersion 链接）；项目 1/3 为空但管理员仍含创建链接；成员无 `manage_versions` 时省略创建链接；self 固定为 `/api/v3/workspaces/{numeric_id}/versions`；元素复用 Version 表示器（无 embedding）。
  - 限制：夹具版本均 `sharing=none` 且项目无层级，跨项目共享分支与后代/祖先 CTE 未验证；版本列表的 filters/sortBy 参数未实现（视为空查询）；非管理员 `manage_types`/`manage_versions` 成功路径与分类非空 defaultAssignee 未验证。

### 录制与验证

- 脚本 `tools/reference/record_project_types.py`、`record_project_categories.py`、`record_project_versions.py`；录制 `project_types_run1/2`（13 用例）、`project_categories_run1/2`（12 用例）、`project_versions_run1/2`（12 用例），共 37 用例，两次一致。
- 兼容测试 `crates/compat-tests/tests/project_types.rs`、`project_categories.rs`、`project_versions.rs`（各 2 个测试覆盖全部用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2am. 星期与非工作日接口（第三十九批）

### 已实现

- `GET /api/v3/days/week` 与 `GET /api/v3/days/week/{day}`：
  - 任意已登录用户可访问（管理员/成员/共享/无权限用户 200；匿名/无效令牌/过期会话 401）。
  - 列表返回 7 个 WeekDay（day 1–7，Monday–Sunday，`working` 由 settings.working_days 的 YAML 列表解析，夹具 1–5 为 true、6–7 为 false），集合 self 为 `/api/v3/days/week`，元素 self 为 `/api/v3/days/week/{day}` 且带标题。
  - 详情仅接受 1–7；0、8、非数字返回通用 404。
- `GET /api/v3/days/non_working` 与 `GET /api/v3/days/non_working/{date}`：
  - 任意已登录用户可访问；列表为未分页空集合（夹具 `non_working_days` 为 0），self 为 `/api/v3/days/non_working?filters=%5B%5D`；详情对有效日期查询不到返回通用 404。
  - 已实现非空 NonWorkingDay 元素表示但夹具无样本未验证。
  - 限制：未实现日期范围依赖的 `GET /api/v3/days` 与 `GET /api/v3/days/{date}`；非法日期格式上游返回 400，本实现返回 404，未录制/对齐；星期名称固定英文，未验证用户语言为 de/zh 时的本地化；`non_working` 的 filters 过滤未实现。

### 录制与验证

- 脚本 `tools/reference/record_days.py`；录制 `evidence/T04/reference/days_run1/2` 共 30 用例（week 17 + non_working 13），两次一致。
- 兼容测试 `crates/compat-tests/tests/days_week.rs`、`crates/compat-tests/tests/days_non_working.rs`（各 2 个测试覆盖相应用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2an. 视图列表（第四十批）

### 已实现

- `GET /api/v3/views`：
  - 任意已登录用户可访问（匿名/无效令牌/过期会话 401）；可见性复刻 `ViewQuery` 的 `Query.visible(user)`：查询需 `(user_id=当前用户 OR public)` 且所属项目满足 `Project.allowed_to(user, :view_work_packages)`，或在用户任意项目有该权限时补充全局 public/自有查询。
  - 管理员返回 8 个视图（id 降序 8→1）；成员（项目 3）、仅共享成员与无权限用户返回空集合；偏移分页默认 `pageSize=20, offset=1, filters=[]`，`pageSize=2&offset=2` 返回 `[6, 5]` 与 previous/next 链接。
  - 元素复用 ViewRepresenter 字段：`_type` 由 `views.type` 按 snake→Pascal 生成（`Views::Gantt`/`Views::WorkPackagesTable`/`Views::TeamPlanner`），含 id/public/starred/name/createdAt/updatedAt，以及 self/query（标题为查询名）/project（href/title）链接。
  - 限制：未实现 `GET /api/v3/views/{id}`（详情嵌入完整 Query 表示器，依赖 queries 端点）；视图列表的 filters/sortBy 未实现（仅接受空 `filters=[]`）；夹具查询全部为项目 1/2 的 public 查询，非管理员自有/全局/私有查询可见性与非标准 view type 未验证。

### 录制与验证

- 脚本 `tools/reference/record_views_list.py`；录制 `evidence/T04/reference/views_list_run1/2` 共 10 用例（管理员成功 3 + 角色空集合/鉴权 7），两次一致。
- 兼容测试 `crates/compat-tests/tests/views_list.rs`（2 个测试覆盖 10 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2ao. Wiki 页面附件集合（第四十一批）

### 已实现

- `GET /api/v3/wiki_pages/{id}/attachments`：
  - 要求已登录（匿名/无效令牌/过期会话 401）；非数字 id 返回 400 `Bad request: id is invalid`；缺失/不可见 Wiki 页面返回通用 404。
  - 可见性复用既有 `find_visible_wiki_page`（`WikiPage.visible`，要求项目 `view_wiki_pages` 权限）：管理员可访问 Wiki 页面 1/2/3，成员/仅共享成员/无权限用户访问项目 1 页面及会话成员均 404。
  - 返回未分页空集合（`_type=Collection`、`total=0`、`count=0`、`_embedded.elements=[]`、`_links.self=/api/v3/wiki_pages/{id}/attachments`）。
  - 限制：夹具附件仅挂在 `Grids::Grid`，Wiki 页面附件为空，仅覆盖空集合；非空 Attachment 元素、Wiki 附件上传/prepare 与项目 3 含 Wiki 页面的成员成功路径未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_wiki_page_attachments.py`；录制 `evidence/T04/reference/wiki_page_attachments_run1/2` 共 12 用例（管理员成功 3 + 不可见/缺失/非法/鉴权 9），两次一致。
- 兼容测试 `crates/compat-tests/tests/wiki_page_attachments.rs`（2 个测试覆盖 12 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2ap. 工作包提醒集合（第四十二批）

### 已实现

- `GET /api/v3/work_packages/{id}/reminders`：
  - 要求已登录（匿名/无效令牌/过期会话 401）；先按工作包可见性解析（缺失/非数字 id/不可见工作包 → 404 工作包专属文案），再校验项目级 `view_work_packages`（仅工作包共享角色无项目级权限 → 403；项目成员 Reader 与管理员 → 200）。
  - 返回固定分页空集合（`_type=Collection`、`total=0`、`count=0`、`pageSize=30`、`offset=1`、`_embedded.elements=[]`），`_links.self` 为 `/api/v3/work_packages/{id}/reminders?offset=1&pageSize=30`，`jumpTo`/`changeSize` 模板花括号按 URL 编码（`%7Boffset%7D`/`%7Bsize%7D`）；忽略 `pageSize`/`offset` 查询参数。
  - 限制：夹具 `reminders` 表为空，仅覆盖空集合；非空 Reminder 元素表示、`upcoming_and_visible_to` 过滤、POST 创建与多提醒冲突未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_work_package_reminders.py`；录制 `evidence/T04/reference/work_package_reminders_run1/2` 共 12 用例（成功 5 + 工作包错误/权限/鉴权 7），两次一致。
- 兼容测试 `crates/compat-tests/tests/work_package_reminders.rs`（2 个测试覆盖 12 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2aq. 共享成员列表（第四十三批）

### 已实现

- `GET /api/v3/shares`：
  - 任意已登录用户可访问（匿名/无效令牌/过期会话 401）；可见性复刻 `Member.visible(user).without_inherited_roles.of_any_entity`：管理员返回全部实体共享；非管理员仅返回 `entity_type='WorkPackage'`、所属项目满足 `Project.allowed_to(user, :view_shared_work_packages)` 且实体工作包对用户可见的非继承（`member_roles.inherited_from IS NULL`）共享。
  - 夹具 share id 5：管理员与项目 3 成员（Reader 具备 `view_shared_work_packages` 且 WP 38 可见）返回 total=1；共享用户本人（无项目级权限）、outsider 返回空集合。
  - 偏移分页默认 `pageSize=20, offset=1, filters=[]`；`pageSize=2&offset=2` 返回空页与 previousByOffset。元素字段 `_type=Share`、id、createdAt、updatedAt，`_links` 含 self（标题为主体名）、project、entity（/api/v3/work_packages/38）、principal（/api/v3/users/6）与 roles 数组（/api/v3/roles/8）。
  - 限制：未实现 `GET /api/v3/shares/{id}`（详情嵌入完整 Project/WorkPackage/Principal/Roles 表示器且按查看者权限裁剪）；仅覆盖 WorkPackage 实体共享，项目查询等其他实体共享未实现；filters/sortBy 未实现；多角色/继承角色/多共享分页未验证。

### 录制与验证

- 脚本 `tools/reference/record_shares_list.py`；录制 `evidence/T04/reference/shares_list_run1/2` 共 10 用例（管理员/成员/共享/无权限可见性 6 + 鉴权 4 类共 10），两次一致。
- 兼容测试 `crates/compat-tests/tests/shares_list.rs`（2 个测试覆盖 10 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2ar. 查询元数据端点（第四十四批）

### 已实现

- 四个端点共用授权 `authorize_in_any_work_package(:view_work_packages)`：管理员/项目成员/工作包共享成员 200，无权限用户 403，匿名/无效令牌/过期会话 401。
- `GET /api/v3/queries/columns/{id}`：属性列子集（id→ID、type→Type、subject→Subject、status→Status、startDate→Start date、dueDate→Finish date、duration→Duration、assignee→Assignee），响应 `QueryColumn::Property`（id、name、self title/name）；未知列 404。
- `GET /api/v3/queries/group_bys/{id}`：分组子集（status→Status、assignee→Assignee、priority→Priority），响应 `QueryGroupBy`；未知 404。
- `GET /api/v3/queries/operators/{id}`：操作符子集（`o`→open (to-do + in progress)、`=`→is、`!`→is not、`**`→everywhere），响应 `QueryOperator`，self href 对 `=`/`!`/`**` 做 URL 编码；未知 404。
- `GET /api/v3/queries/sort_bys/{column}-{direction}`：支持上述列子集与 asc/desc，响应 `QuerySortBy`（displayable=true、name=`{caption} (Ascending|Descending)`、self/column/direction 链接，direction 指向 `urn:openproject-org:api:v3:queries:directions:{direction}`）；未知列/非法方向/无分隔符 404。
- 限制：仅覆盖上述属性列/分组/操作符子集；特殊关系列表示器、完整 Query.available_columns/groupable/sortable 集合、其余操作符与本地化标题（固定英文）未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_query_metadata.py`；录制 `evidence/T04/reference/query_metadata_run1/2` 共 52 用例（columns 16 + group_bys 11 + operators 12 + sort_bys 13），两次一致。
- 兼容测试 `crates/compat-tests/tests/query_columns.rs`、`query_group_bys.rs`、`query_operators.rs`、`query_sort_bys.rs`（各 2 个测试覆盖相应用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2as. 查询过滤器元数据（第四十五批）

### 已实现

- `GET /api/v3/queries/filters/{id}`：
  - 授权复用 `authorize_in_any_work_package(:view_work_packages)`：管理员/项目成员/工作包共享成员 200，无权限用户 403，匿名/无效令牌/过期会话 401。
  - 支持过滤器子集：status→Status、assignee→Assignee、priority→Priority、project→Project、version→Version、type→Type、subject→Subject、createdAt→Created on、updatedAt→Updated on；未知过滤器 404。
  - 响应 `_type=QueryFilter`、`id`、`_links.self`（href `/api/v3/queries/filters/{id}`，title 为标题）；与上游一致不含 `name` 顶层字段。
  - 限制：仅覆盖上述 9 个过滤器；其余已注册过滤器、角色/权限过滤差异与本地化标题（固定英文）未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_query_filters.py`；录制 `evidence/T04/reference/query_filters_run1/2` 共 17 用例（过滤器 9 + 未知/权限/鉴权 8），两次一致。
- 兼容测试 `crates/compat-tests/tests/query_filters.rs`（2 个测试覆盖 17 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2at. 查询过滤器实例 schema（第四十六批）

### 已实现

- `GET /api/v3/queries/filter_instance_schemas/{id}`：
  - 授权复用 `authorize_in_any_work_package(:view_work_packages)`：管理员/项目成员/工作包共享成员 200，无权限用户 403，匿名/无效令牌/过期会话 401；未知 schema 404。
  - 支持 status/assignee/priority 三个过滤器实例 schema，响应 `_type=QueryFilterInstanceSchema`：
    - `status`：operator 依赖包含 `o`/`to_do`/`in_progress`/`c`（空对象）、`%3D`/`%21`（`values` 为 `[]Status` schema）、`%2A`（空对象）。
    - `assignee`：`%3D`/`%21`（values `[]User`）、`%2A`/`%21%2A`（空对象）。
    - `priority`：`%3D`/`%21`（values `[]Priority`）。
  - schema 固定属性 `name`（String/Name/options {}）、`filter`（QueryFilter/Filter）、`operator`（QueryOperator/Operator）与 self 链接。
  - 限制：仅覆盖 3 个过滤器实例 schema 且为静态表示；其余已注册过滤器依赖、form_embedded/权限对依赖项的影响与集合端点 `GET /api/v3/queries/filter_instance_schemas` 未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_query_filter_schemas.py`；录制 `evidence/T04/reference/query_filter_schemas_run1/2` 共 13 用例（管理员 3 个 schema + 成员/共享对照 4 + 未知/权限/鉴权 6），两次一致。
- 兼容测试 `crates/compat-tests/tests/query_filter_schemas.rs`（2 个测试覆盖 13 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2au. 帮助文本附件集合（第四十七批）

### 已实现

- `GET /api/v3/help_texts/{id}/attachments`：
  - 要求已登录（匿名/无效令牌/过期会话 401）；非数字 id 返回 400 `Bad request: id is invalid`；有效 id 但帮助文本不可见/不存在返回通用 404。
  - 夹具 `attribute_help_texts` 为空，管理员/成员/仅共享成员/无权限用户及会话成员访问 id 1、id 0 均返回 404；已实现可见帮助文本的空未分页附件集合分支（self `/api/v3/help_texts/{id}/attachments`），但夹具无样本未验证。
  - 限制：仅覆盖 404/400/鉴权路径与空集合代码分支；非空 Attachment 元素、帮助文本附件上传/prepare 与可见帮助文本成功路径未验证。

### 录制与验证

- 脚本 `tools/reference/record_help_text_attachments.py`；录制 `evidence/T04/reference/help_text_attachments_run1/2` 共 10 用例（管理员 3 + 角色/鉴权 7），两次一致。
- 兼容测试 `crates/compat-tests/tests/help_text_attachments.rs`（2 个测试覆盖 10 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2av. 时间条目 schema（第四十八批）

### 已实现

- `GET /api/v3/time_entries/schema`：
  - 授权复刻 `authorize_in_any_work_package([log_own_time, edit_own_time_entries])` 或 `authorize_in_any_project([log_time, view_time_entries, edit_time_entries])`（项目需启用 `costs` 模块）：夹具仅管理员 200，成员/仅共享成员/无权限用户 403，匿名/无效令牌/过期会话 401；忽略查询参数。
  - 返回 `_type=Schema`、`_dependencies=[]` 的静态 schema，字段依次为 id/createdAt/updatedAt/spentOn/startTime/endTime/hours/comment/ongoing/user/entity/project/activity（含类型、名称、required/hasDefault/writable、options 或 location+links），`_links.self` 为 `/api/v3/time_entries/schema`。
  - 限制：静态 schema 仅覆盖夹具配置；非管理员带时间权限成功路径、自定义字段注入、依赖项（project/entity）与 form_embedded 未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_time_entry_schema.py`；录制 `evidence/T04/reference/time_entry_schema_run1/2` 共 9 用例（管理员 2 + 权限/鉴权 7），两次一致。
- 兼容测试 `crates/compat-tests/tests/time_entry_schema.rs`（2 个测试覆盖 9 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2aw. 工作区详情别名（第四十九批）

### 已实现

- `GET /api/v3/workspaces/{id}`：
  - 复用项目详情处理器：按 id 或 identifier 解析可见项目；管理员（工作区 3/1 与 `ref-p1`）、项目 3 成员与会话成员 200，且响应按查看者权限裁剪（共享成员仅保留 categories/favor/schema 等公共链接）；outsider、缺失 999 与非数字 id 返回通用 404；匿名/无效令牌/过期会话 401。
  - 响应与 `GET /api/v3/projects/{id}` 一致：`_type=Project`，self 指向 `/api/v3/projects/{numeric_id}`（仅请求路径为 workspaces 别名）。
  - 限制：仅实现 GET 别名；workspaces 的 PATCH/DELETE/update_form 等写入别名未实现；项目详情其余限制沿用既有说明。

### 录制与验证

- 脚本 `tools/reference/record_workspace_detail.py`；录制 `evidence/T04/reference/workspace_detail_run1/2` 共 12 用例（可见项目成功 6 + 错误/鉴权 6），两次一致。
- 兼容测试 `crates/compat-tests/tests/workspace_detail.rs`（2 个测试覆盖 12 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2ax. 用户工作时间与非工作时间集合（第五十批）

### 已实现

- `GET /api/v3/users/{id}/working_hours`、`GET /api/v3/users/{id}/non_working_times`：
  - 用户解析复刻 `User.visible.find_by_unique!`：`me`、数字 id 与登录名均可解析；目标用户须对当前用户可见（管理员、自我、同项目、同组或全局 `view_all_principals`），否则返回通用 404。
  - 授权：目标为本人直接 200；非本人需当前用户拥有全局 `manage_working_times`（管理员默认授予），否则同样返回通用 404（不返回 403）；匿名/无效令牌/过期会话 401。
  - `working_hours` 按 `valid_from DESC` 返回未分页 `UserWorkingHours` 集合（`validFrom`、周一至周日小时数按分钟/60 保留两位、`availabilityFactor`，self 为 `/api/v3/users/{user_id}/working_hours/{id}`，user 链接含标题）。
  - `non_working_times` 支持可选 `year` 参数（缺省或空值取当前年份），按与目标年份重叠过滤并按 `start_date ASC` 返回未分页 `UserNonWorkingTime` 集合（`startDate`、`endDate`、self 为 `/api/v3/users/{user_id}/non_working_times/{id}`，user 链接含标题）；非法整数（如 `year=abc`）返回 400 `BadRequest` `Bad request: year is invalid`。
  - 两个集合的 self 均指向 `/api/v3/users/{numeric_id}/...`（即使请求使用 `me` 或登录名）。
  - 限制：夹具 `user_working_hours` 与 `user_non_working_times` 为空，录制证据覆盖空集合、权限/鉴权与 `year` 参数路径；元素表示器按原版表示器实现，并用临时构造的非空数据（含小数小时、跨年区间、排序与 `year` 过滤）与参照端逐字节对照后已还原，未持久化为夹具样本；非管理员带 `manage_working_times` 成功路径、极端年份、POST/PATCH/DELETE 与单条 GET 未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_working_times.py`；录制 `evidence/T04/reference/working_times_run1/2` 共 43 用例（working_hours 19 + non_working_times 24，含 `year` 缺省/2024/2025/空/非法），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/working_times.rs`（2 个测试覆盖 43 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2ay. 值 schema、提醒与通知集合（第五十一批）

### 已实现

- `GET /api/v3/values/schemas/{property}`：
  - 登录用户可访问（匿名/无效令牌/过期会话 401）；`property` 须匹配 `^[a-z][a-zA-Z0-9]*$`，不匹配（大写开头、下划线等）返回 400 `BadRequest` `Bad request: property is invalid`。
  - 支持 `startDate`（Start date/Date）、`dueDate`（Finish date/Date）、`date`（Date/Date）、`note`（Note/String）四个静态 schema；其余合法标识返回 404。
  - 响应 `_type=Schema`、`_dependencies=[]`，`property`/`value` 两段 schema（type/name/required=true/hasDefault=false/writable=false/options={}），`_links.self` 为 `/api/v3/values/schemas/{property}`。
  - 限制：仅覆盖 4 个静态 property 且名称固定英文；Values 写入端点未实现。
- `GET /api/v3/reminders`：
  - 任意登录用户返回空 OffsetPaginatedCollection（pageSize=30、offset=1，无 previous/next）；完全忽略查询参数（pageSize/offset/filters 等）；匿名/无效令牌/过期会话 401。
  - 限制：夹具 `reminders` 为空；非空 Reminder 元素、upcoming_and_visible_to 过滤与更新/删除未实现/未验证。
- `GET /api/v3/notifications` 与 `GET /api/v3/notifications/{id}`：
  - 任意登录用户访问集合返回空通知集合：默认 pageSize=20（settings per_page_options 首项）、offset=1；`pageSize=-1`/超最大值取最大页大小，非数字 pageSize 得 0，offset<=0/非数字得 1；仅在 page>1 时输出 previousByOffset。
  - `filters` 支持空数组 `[]`，malformed/空值/未知过滤器返回 400 `InvalidQuery`（如 `Filters Foo filter does not exist.`）；`sortBy` 支持 id/reason/project/readIAN（readIAN 规范化输出 readIan）与 asc/desc，空数组省略 sortBy，非法 JSON/未知列/非法方向返回对应 400 `InvalidQuery`。
  - 集合 links 按 filters、offset、pageSize、sortBy 的顺序编码；详情路由对任意 id（含非数字）返回通用 404；匿名/无效令牌/过期会话 401。
  - 限制：夹具 `notifications` 为空；非空 Notification 元素、detailsSchemas 嵌入、NotificationQuery 非空过滤器值校验与分页/排序全量列未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_values_reminders_notifications.py`；录制 `evidence/T04/reference/values_reminders_notifications_run1/2` 共 54 用例（values 13 + reminders 10 + notifications 31），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/values_reminders_notifications.rs`（2 个测试覆盖 54 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2az. 日期集合（第五十二批）

### 已实现

- `GET /api/v3/days`：
  - 任意登录用户可访问（匿名/无效令牌/过期会话 401）。
  - 支持 DayQuery 过滤器子集：`date`（仅 `<>d`）与 `working`（`=`/`!` 配合 `t`/`f`，取反语义按原版）。
  - `date` 支持 2 个日期（from/to，额外值忽略）、仅 from（to 取 from 下月月末）、仅 to（from 取 to 当月月初）；非法操作符返回 400 `Filters Date is not set to one of the allowed values.`，非法日期返回 400 `Filters Date is not a valid date.`，from 晚于 to 返回空集合。
  - `working` 非法操作符返回 400 `Filters Working is not set to one of the allowed values.`，非法值返回 400 `Filters Working filter has invalid values.`。
  - 按 date ASC 输出未分页 Collection：Day 元素含 `date`、英文星期 `name`、`working`、self/weekday 链接；非工作日追加 `nonWorkingReasons`（非工作日周几引用 `/api/v3/days/week/{dow}`，non_working_days 行引用 `/api/v3/days/non_working/{date}`）。
  - 集合 self 链接为 `/api/v3/days?filters=<规范化 filters JSON 的 URL 编码>`。
  - 限制：仅支持 date/working 过滤与固定/单端日期区间（日期值按 `-` 分隔数字解析，未覆盖 Ruby Date.parse 的全部宽松格式及相对日期操作符）；未录制无过滤器默认当前月区间（随当前日期漂移）；`GET /api/v3/days/{date}` 详情、本地化星期名称与其余 filters/sortBy 未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_days_range.py`；录制 `evidence/T04/reference/days_range_run1/2` 共 24 用例（成功 14 + 400 7 + 401 3），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/days_range.rs`（2 个测试覆盖 24 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2ba. 工作时间/非工作时间单条详情与日期详情（第五十三批）

### 已实现

- `GET /api/v3/users/{id}/working_hours/{working_hours_id}` 与 `GET /api/v3/users/{id}/non_working_times/{non_working_time_id}`：
  - 复用用户解析（me/数字 id/登录名）与可见性/`manage_working_times` 授权；目标为他人且无权限统一 404；记录不存在、非数字 record id 或 0 返回通用 404；匿名/无效令牌/过期会话 401。
  - 成功时返回单个 `UserWorkingHours`/`UserNonWorkingTime` 元素（复用集合元素表示器与 self/user 链接）。
  - 限制：夹具两表为空，持久录制覆盖 404/鉴权路径（20 用例）；成功响应已用临时单条数据（工作时段含小时换算/可用系数、非工作区间）与参照端逐字节对照后还原，未持久化夹具样本。
- `GET /api/v3/days/{date}`：
  - 复用 `Day` 默认作用域（当月 1 日至下月末）；目标日期须为合法日期且位于作用域内，返回 `Day` 元素（working、self/weekday 链接及非工作日的 nonWorkingReasons），否则通用 404；匿名/无效令牌/过期会话 401。
  - 限制：默认作用域随当前日期漂移，持久录制覆盖历史日期/非法日期/会话 404 与鉴权（7 用例）；工作日与周末成功响应已用当前月日期（2026-12-17 Thursday、2026-12-20 Sunday）与参照端逐字节对照，未写入持久录制以免时间老化。

### 录制与验证

- 脚本 `tools/reference/record_detail_paths.py`；录制 `evidence/T04/reference/detail_paths_run1/2` 共 28 用例（whrec 11 + nwt 10 + day 7），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/detail_paths.rs`（2 个测试覆盖 28 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2bb. 能力上下文、AI 文本动作与空详情路径（第五十四批）

### 已实现

- `GET /api/v3/capabilities/contexts/global`：任意登录用户返回固定 `CapabilityContext`（id=global，self 指向 `/api/v3/capabilities/contexts/global`），忽略查询参数；匿名/无效令牌/过期会话 401。
- `GET /api/v3/ai_text_actions`：任意登录用户返回空未分页 Collection（self `/api/v3/ai_text_actions`），忽略查询参数；匿名/无效令牌/过期会话 401。
- `GET /api/v3/revisions/{id}`、`GET /api/v3/custom_fields/{id}`、`GET /api/v3/custom_options/{id}`、`GET /api/v3/posts/{id}`：登录用户任意 id（含非数字）返回通用 404；匿名/无效令牌/过期会话 401。
- 限制：Capability 仅实现 global 上下文；AI 文本动作在当前夹具/配置下为空集合，非空动作表示与筛选未验证；四个详情端点夹具为空（changesets/custom_fields/messages 等为空），仅覆盖 404/鉴权路径，非空元素、custom_fields 层级 items 与 posts 附件未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_static_empty_details.py`；录制 `evidence/T04/reference/static_empty_details_run1/2` 共 45 用例（cap 8 + ai 9 + revisions 7 + custom_fields 7 + custom_options 7 + posts 7），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/static_empty_details.rs`（2 个测试覆盖 45 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2bc. 全局查询详情（第五十五批）

### 已实现

- `GET /api/v3/queries/{id}`：
  - 授权复刻 QueryPolicy show（`view_work_packages` 可见且 `query.public` 或为所有者）：管理员访问全局查询 1/2 返回 200；成员/共享/无权限用户 404；缺失或非数字 id 404；匿名/无效令牌/过期会话 401。
  - 复刻 QueryRepresenter 全局查询结构：`_type=Query`、starred/id/name/createdAt/updatedAt、filters（TypeQueryFilter/ParentQueryFilter，类型值链接与父级模板值）、includeSubprojects/sums/public/hidden（按 views 是否存在计算）/timelineVisible/showHierarchies/timelineZoomLevel/timelineLabels/timestamps/highlightingMode。
  - `_embedded` 顺序为 user（与 `/api/v3/users/{id}` 等价的完整 User 表示）、sortBy（QuerySortBy 资源）、columns、highlightedAttributes、results（空 WorkPackageCollection 0/0/20/1，含 self/jumpTo/changeSize/editWorkPackage/createWorkPackage/createWorkPackageImmediate 与 8 种导出 representations：PDF Table、PDF Report with images、PDF Report、XLS、XLS with descriptions、XLS with relations、CSV、Atom）。
  - `_links` 含 self（title 为查询名）、project（href=null）、results、star、schema、update/updateImmediately/updateOrderedWorkPackages/delete、user、sortBy、groupBy（空链接）、columns、highlightedAttributes；结果链接查询串按 columns[]、filters、highlightedAttributes[]、includeSubprojects、offset、pageSize、showHierarchies、showSums、sortBy 排序编码，父级模板值在查询串中以 `["{id}","templated"]` 表示。
  - 限制：仅覆盖全局查询 1/2（项目查询 3–28 需要项目嵌入与非空 WorkPackageCollection，未实现/未验证）；当前夹具全局查询仅 type/parent 过滤与 status desc/sprint asc/position asc 排序；自定义查询参数对 self 链接的影响、groupBy、star/unstar 写路径与 `/queries/default` 未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_query_detail.py`；录制 `evidence/T04/reference/query_detail_run1/2` 共 13 用例（管理员成功 2 + 404 8 + 401 3），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/query_detail.rs`（2 个测试覆盖 13 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2bd. AI 文本动作子资源、层级项与 OAuth Client 详情（第五十六批）

### 已实现

- `GET /api/v3/work_packages/{id}/ai_text_actions`：
  - 复用工作包可见性（不可见/缺失/非数字返回专属 404 `The work package you are looking for cannot be found or has been deleted.`），可见时要求 `edit_work_packages` 权限（项目 3 成员/共享成员返回 403 `MissingPermission`）；管理员返回空未分页集合，self 指向 `/api/v3/work_packages/{id}/ai_text_actions`；匿名/无效令牌/过期会话 401。
- `GET /api/v3/projects/{id}/ai_text_actions?typeId={id}`：
  - `typeId` 缺失或空返回 400 `Bad request: typeId is missing`，非整数返回 400 `Bad request: typeId is invalid`；项目须可见且具备 `add_work_packages` 权限（项目 3 成员 403，不可见项目 404）；`typeId` 须属于项目启用类型，否则 404；管理员成功返回空集合，self 指向 `/api/v3/projects/{numeric_id}/ai_text_actions?typeId={type_id}`；匿名/无效令牌/过期会话 401。
- `GET /api/v3/ai_text_transform_runs/{uuid}`：登录用户任意 uuid（含非 UUID）返回通用 404；鉴权失败 401。
- `GET /api/v3/oauth_client_credentials/{id}`：仅管理员可访问（非管理员 403 `MissingPermission`）；管理员任意 id（含非数字）返回 404；匿名/无效令牌/过期会话 401。
- `GET /api/v3/custom_fields/{id}/items`、`GET /api/v3/custom_field_items/{id}`、`GET /api/v3/custom_field_items/{id}/branch`：登录用户数字 id 返回 404；前两者中的 `custom_fields/{id}/items` 与 `custom_field_items/{id}/branch` 对非数字 id 返回 400 `Bad request: id is invalid`（`custom_field_items/{id}` 非数字为 404）；匿名/无效令牌/过期会话 401。
- 限制：AI 文本动作在当前夹具/配置下为空集合，未覆盖非空动作、`typeId` 负值/大数边界与其它模型错误；AI 运行详情夹具为空仅覆盖 404/鉴权路径，`after` 校验与成功运行表示未验证；OAuth Client 夹具为空仅覆盖 404/403/鉴权路径；自定义字段层级 items 仅在 custom_fields 为空时验证 404/400/鉴权，层级列表/分支成功表示、`parent`/`depth`/`project` 参数与可见性过滤未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_ai_hierarchy_details.py`；录制 `evidence/T04/reference/ai_hierarchy_details_run1/2` 共 61 用例（wp AI 12 + project AI 13 + transform runs 7 + oauth client 8 + custom field items 7 + item 7 + branch 7），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/ai_hierarchy_details.rs`（2 个测试覆盖 61 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2be. 共享详情（第五十七批）

### 已实现

- `GET /api/v3/shares/{id}`：
  - 复用 `Member.where.not(entity: nil).visible(current_user)` 可见性：管理员与项目 3 成员可读取 id 5；共享接收者 user6、outsider、缺失/非实体 id 1、缺失 id 999 与非数字 id 返回通用 404；匿名/无效令牌/过期会话 401。
  - 响应 `_type=Share`、id、createdAt/updatedAt，`_embedded` 依次为 project（与 `/api/v3/projects/{id}` 去 `_embedded` 相同）、entity（与 `/api/v3/work_packages/{id}` 去 `_embedded` 相同）、principal（与 `/api/v3/users/{id}` 相同，含成员视角的裁剪表示）、roles（与 `/api/v3/roles/{id}` 相同）；`_links` 依次 self（title 为 principal 名）、project、entity、principal、roles。
  - 限制：夹具仅 1 条非继承 WorkPackage 共享（id 5）；继承角色/多角色、其他实体类型、Group/PlaceholderUser 主体、detail 与 list 在 inherited_from 过滤差异及更多可见性分支未验证。

### 录制与验证

- 脚本 `tools/reference/record_share_detail.py`；录制 `evidence/T04/reference/share_detail_run1/2` 共 12 用例（成功 3 + 404 6 + 401 3），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/share_detail.rs`（2 个测试覆盖 12 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2bf. 视图详情（第五十八批）

### 已实现

- `GET /api/v3/views/{id}`：
  - 复用 ViewQuery 可见性：管理员可读取夹具全部 8 条视图；成员/共享/outsider、缺失 999 与非数字 id 返回通用 404；匿名/无效令牌/过期会话 401。
  - 视图字段 `_type`（Gantt/WorkPackagesTable/TeamPlanner 映射）、id、public、starred、name、createdAt、updatedAt；`_embedded.query` 为无 `_embedded` 的 QueryRepresenter（含 project 链接、schema 指向 `/api/v3/workspaces/{identifier}/queries/schema`、columns/highlightedAttributes/sortBy/groupBy 链接、按项目视图生成的 results 链接 `/api/v3/workspaces/{project_id}/work_packages?...`），`_embedded.project` 为与 `/api/v3/projects/{id}` 等价的完整 Project 表示；`_links` 依次 self/query/project。
  - 扩展查询视图构建以支持项目查询：status/type/assignee/targetVersion 过滤值解析、空 column_names 默认列（id/subject/type/status/assignee/priority）、groupBy、done_ratio→percentageDone、项目 schema 链接、results 查询串的 columns/groupBy 省略规则。
  - 限制：仅覆盖夹具 8 条项目视图的 admin 读取；`GET /api/v3/queries/{id}` 项目查询（3–28）仍因需要非空 WorkPackageCollection 与 schemas 嵌入而未开放；视图写操作、非管理员可见项目视图、其他过滤器与自定义查询参数未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_view_detail.py`；录制 `evidence/T04/reference/view_detail_run1/2` 共 18 用例（成功 8 + 404 7 + 401 3），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/view_detail.rs`（2 个测试覆盖 18 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2bg. Actions 动作目录（第五十九批）

### 已实现

- `GET /api/v3/actions`：
  - 任意登录用户可访问（匿名/无效令牌/过期会话 401）；返回 v18.0.2 静态 89 条 Action 目录（保持原版顺序与重复项），元素为 `{id, _type: "Action", _links.self}`。
  - 默认 offset=1/pageSize=20（settings 值）；`pageSize=-1`/超最大 1000 取最大，非数字 pageSize/offset 解析为 0 并输出 offset=0/pageSize=0；链接顺序 self/jumpTo/changeSize/nextByOffset/previousByOffset（next 在 previous 前），查询串按 filters/offset/pageSize/select 排序（`select=*,elements/*` 经 URL 编码）。
  - 支持 `filters=[{"id":{"operator":"=","values":[...]}}]`（含重复项过滤）与 `!` 排除、空 filters；未知过滤器/malformed 与 sortBy 非法分别返回 400 `InvalidQuery`（`Filters Foo filter does not exist.` 等）。
  - 响应格式复刻原版 SQL Representer 的 `": "` / `", "` 空格风格（单行无换行）。
- `GET /api/v3/actions/{*id}`：登录用户按完整 action id（可含 `/`）返回单个 Action；未知 id 返回通用 404；鉴权失败 401。
- 限制：静态目录来自 v18.0.2 权限契约（保留重复项），未动态关联插件权限；仅实现 id 过滤器、空/无排序校验与默认 select 投影，其余过滤器/排序/自定义 select 字段未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_actions.py`；录制 `evidence/T04/reference/actions_run1/2` 共 23 用例（列表成功 9 + 详情成功 4 + 400 3 + 404 1 + 401 6），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/actions.rs`（2 个测试覆盖 23 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2bh. 会议列表与详情（第六十批）

### 已实现

- `GET /api/v3/meetings`：
  - 复用 MeetingQuery 默认范围（排除 template=true 与 state=cancelled(4)，可见性按项目 active + `meetings` 模块 + `view_meetings` 权限）：管理员见 5 条非模板会议（按 start_time DESC）；成员/共享/outsider 见空集合；匿名/无效令牌/过期会话 401。
  - 默认 offset=1/pageSize=20 分页与 previous/next 链接、空 filters 校验与 sortBy 空校验；集合 links 按 self/jumpTo/changeSize/previous/next 及管理员可创建时的 createMeetingImmediately/createMeeting 输出。
  - Meeting 列表元素（不含 `_embedded`）字段顺序为 `_type`/id/title/lockVersion/startTime/endTime/duration/state/agendaSortingMode/template/notify/createdAt/updatedAt + links（attachments/addAttachment/self/schema/update/updateImmediately/delete/agendaItems/sections/recurringMeeting/author/participants/project）。
- `GET /api/v3/meetings/{id}`：
  - 按会议可见性返回 6 条夹具会议（含模板 meeting1）；缺失/非数字/成员/共享/outsider 返回通用 404；鉴权失败 401。
  - 详情 `_embedded` 顺序为 attachments/author/participants/project（author 与 participants 复用完整 UserRepresenter，project 复用去 `_embedded` 的 ProjectRepresenter）；模板系列会议省略 delete 链接；duration 由小时转换为 ISO（PT1H），endTime 由 start_time + duration 计算。
  - 限制：仅支持空 filters 与默认排序；MeetingQuery 过滤器（project/time/attended_user/invited_user/author/dates/recurring/title/state）、sortBy（id/start_time）、会议附件/议程项/章节/大纲/重复会议与写操作未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_meetings.py`；录制 `evidence/T04/reference/meetings_run1/2` 共 27 用例（成功 15 + 404 6 + 401 6），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/meetings.rs`（2 个测试覆盖 27 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2bi. 会议子资源与工作包议程项（第六十一批）

### 已实现

- `GET /api/v3/meetings/{id}/sections` 与 `GET /api/v3/meetings/{id}/sections/{section_id}`、`GET /api/v3/meeting_sections/{id}`：
  - 章节可见性复用会议可见性（Meeting.visible：非取消 + 项目 active/meetings 模块/view_meetings 权限），全局与嵌套详情均嵌入去 `_embedded` 的完整 Meeting 表示。
  - 章节列表返回非 backlog 章节（按 position）+ 解析后的 backlog 章节；backlog 解析遵循 Meeting#backlog 规则：非模板重复会议使用 recurring_meeting 模板会议的 backlog（夹具 meeting2–6 均解析到 section1），backlog 标题按 meeting.recurring? 返回 `Series backlog`（非重复为 `Agenda backlog`）。
  - 嵌套单条支持本节非 backlog 章节或解析出的 backlog 章节；未解析到的自有 backlog 章节（如 meeting2 section3）返回 404。
- `GET /api/v3/meeting_agenda_items/{id}`、`GET /api/v3/meetings/{id}/agenda_items`、`GET /api/v3/meetings/{id}/agenda_items/{agenda_item_id}`：
  - 全局/嵌套可见性与归属校验（跨会议 item 404、缺失/非法子 ID 404、非法会议 ID 400 `Bad request: id is invalid`、未认证 401）。
  - 列表按非 backlog 章节 position + item position（vote_based 时插入 vote_score DESC）+ backlog 章节 items 顺序；元素默认嵌入 `section` 与 `outcomes`，链接顺序 self/meeting/author/presenter/section/outcomes/workPackage；成功详情嵌入 meeting/author/presenter/workPackage/section/outcomes（workPackage 复用工作包完整表示且去 `_embedded`）。
  - 字段顺序：`voteScore` 置前，随后 `_embedded`/`_type`/id/title(可选)/notes/position/durationInMinutes/itemType/lockVersion/createdAt/updatedAt/`_links`；work_package 类型 item 省略 title；linked work_package 复用 `work_package_detail_view` 可见性。
  - 议程笔记 Markdown 最小实现（段落切分 + `**加粗**` + HTML 转义），匹配夹具全部 6 种 notes。
- `GET /api/v3/meetings/{id}/agenda_items/{agenda_item_id}/outcomes`、`.../outcomes/{outcome_id}`、`GET /api/v3/meeting_outcomes/{id}`：空集合（自链接按外层 meeting/item id）、结论 404 与鉴权 401、非法 `agenda_item_id` 400。
- `GET /api/v3/meetings/{id}/attachments`：复用会议可见性，返回空集合（total 取附件计数，夹具为 0）与自链接；未认证/不可见 404/401。
- `GET /api/v3/work_packages/{id}/meeting_agenda_items`：工作包可见性校验（不可见/缺失返回工作包专用 404 文案），按 `work_package_id` 直接关联或 `meeting_outcomes.work_package_id` 间接关联查询，仅非模板且可见会议，按 `meetings.start_time ASC` 排序；元素嵌入 meeting/section/outcomes（meeting 复用去 `_embedded` 的完整会议表示）。
- 新增仓储读取方法（`find_visible_meeting_section`、`list_meeting_sections_for_meeting`、`find_visible_meeting_agenda_item`、`find_meeting_agenda_item_in_meeting`、`list_meeting_agenda_items_for_meeting`、`list_visible_meeting_agenda_items_by_work_package`、`list_meeting_outcomes_for_item`、`find_visible_meeting_outcome` 等）与 backlog 解析、vote_score 聚合。

### 限制

- 会议结论夹具为空（`meeting_outcomes=0`）：结论详情非空表示器、作者/工作包嵌入仅按源码结构实现，未获录制验证；结论写操作未实现。
- 会议附件夹具为 0：`/meetings/{id}/attachments` 仅返回空元素集合（total 计数），非空 Attachment 元素、过滤器/排序、上传与 prepare 未实现/未验证。
- 议程项 upvote/downvote 链接仅在 vote_based、非模板、非关闭/取消且非 backlog 议程项出现；夹具会议全为 manual 排序且无 emoji_reactions，故动态投票分支未验证。
- 议程项基础表示默认不含取消/关闭等更多分支；议程笔记 Markdown 仅段落与加粗，其余 CommonMark 语法未实现。
- 议程项/章节/结论的 POST/PATCH/DELETE、移动/复制/转工作包与投票写接口未实现（T05 范围）。
- 工作包议程项关联依赖 `meeting_outcomes.work_package_id` 间接分支，夹具无 outcomes 数据，该分支未验证。

### 录制与验证

- 脚本 `tools/reference/record_meeting_subresources.py`；录制 `evidence/T04/reference/meeting_subresources_run1/2` 共 81 用例（200 24 + 404 40 + 401 16 + 400 1），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/meeting_subresources.rs`（2 个测试覆盖 81 用例 + 两次录制一致性，逐字节比对响应体与核心响应头）：通过。

## 2bj. 表单 Schema 只读子集（第六十二批）

### 已实现

- `GET /api/v3/meetings/schema`：已认证后可读；需存在 active、启用 `meetings` 模块且具备 `view_meetings` 权限的项目，否则 403 MissingPermission（成员仅在未启用 meetings 模块的项目有权限也返回 403）。成功返回 v18.0.2 Meeting schema 固定属性集合（id/title/location/duration/startTime/endTime/state/agendaSortingMode/sharing/template/notify/project/lockVersion/createdAt/updatedAt），会议模块成功与错误响应均不携带 `Link: </api/v3/openapi.json>; rel="service-desc"` 头。
- `GET /api/v3/memberships/schema`：需任一项目 `view_members` 或 `manage_members` 权限，否则 403；返回 Membership schema（id/createdAt/updatedAt/notificationMessage(`location:"_meta"`)/project/principal/roles）。
- `GET /api/v3/projects/schema` 与 `GET /api/v3/workspaces/schema`：任意已认证用户；两者响应相同且 self 均指向 `/api/v3/workspaces/schema`；`parent.required` 按全局 `add_project` 权限输出 false（管理员）或 true（其他用户）。
- `GET /api/v3/users/schema`：任意已认证用户；管理员与普通用户两套 writable 标记（管理员 login/admin/firstName/lastName/identityUrl/language/password 为 true；普通用户为 false，email/status/language 保持 true）。
- `GET /api/v3/work_packages/schemas/sums`：需任一可见工作包权限（含共享工作包主体；无权返回通用 404），返回汇总 schema（estimatedTime/storyPoints/remainingTime/percentageDone/overallCosts/laborCosts/materialCosts）。
- 新增 `user_has_project_module_permission_in_any_project`（权限 + 模块启用联合判断）；错误响应支持按模块省略 service-desc Link 头，保持 InvalidCredentials 始终不携带 Link。schema 响应体模板由录制结果生成于 `crates/web/src/schema_bodies.rs`，只替换 API root 与动态布尔。

### 限制

- 仅覆盖夹具无自定义字段场景：项目/用户/工作包 schema 的自定义字段注入与项目 `_attributeGroups` 非空分支未实现；项目 status/statusExplanation 的按对象 writable 判断（如归档项目）与其他非 root 上下文未验证。
- 会议/成员 schema 仅实现默认 schema 端点，未实现 form 端点与 form_embedded 变体；queries/users/projects 的其余嵌套 schema 端点未实现。
- Document、Grid、Portfolios/Programs、RecurringMeetings、Queries schema（约 54KB）与工作包列表/查询结果（约 80–146KB，含嵌入 schemas/非空 WorkPackageCollection）等更大响应端点尚未实现。
- Schema 内容为 v18.0.2 静态属性集合与固定 options/links；企业/模块动态扩展字段未纳入。

### 录制与验证

- 脚本 `tools/reference/record_schemas.py`；录制 `evidence/T04/reference/schemas_run1/2` 共 45 用例（200 19 + 401 17 + 403 8 + 404 1），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/schemas.rs`（2 个测试覆盖 45 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2bk. 周期会议与版本工作区（第六十三批）

### 已实现

- `GET /api/v3/recurring_meetings`：已认证可读；可见性复用会议可见性（项目 active + `meetings` 模块 + `view_meetings` 权限）。默认/空 filters 分页（offset 默认 1、pageSize 默认 20），collection links 为 self/jumpTo/changeSize/previousByOffset/nextByOffset 且固定携带 `filters=%5B%5D`。元素 `RecurringMeeting`：`_type`/id/title/frequency/interval/endAfter/endDate(`null` 显式输出)/timeZone/startTime/duration/notify/createdAt/updatedAt 及 links（self/updateImmediately/delete/template/occurrences*/author/project）；空值字段（monthly*/iterations/location）省略；模板关联 meeting 的 location/duration/notify 映射到表示；成员/共享/outsider 返回空集合；匿名/无效令牌/过期会话 401。
- `GET /api/v3/recurring_meetings/{id}`：按同一可见性返回详情（夹具仅管理员可见 weekly/never 一条）；详情 `_embedded` 顺序 author/project（复用完整 User 与去 `_embedded` 的 Project）；updateImmediately/delete 链接按项目 `edit_meetings`/`delete_meetings` 权限输出；缺失/不可见/非数字 id 返回 404（非数字 id 使用标准带 Link 头的 404，与其它会议模块响应不同）；会议模块正常与业务错误响应不携带 service-desc Link 头。
- `GET /api/v3/versions/{id}/projects` 与 `GET /api/v3/versions/{id}/workspaces`：别名响应一致，collection self 始终指向 `/api/v3/versions/{id}/workspaces`；非数字 id 在鉴权前返回 400 `Bad request: id is invalid`（匿名/无效令牌同样 400）；有效 id 先校验版本可见性（管理员 200，成员/共享/outsider/session_member 404，缺失 999 404），成功后复用 ProjectQuery 默认可见项目分页列表（管理员见 4 个项目，元素复用去 `_embedded` 的 ProjectHal，links 带 csv/xls representations），支持 pageSize/offset。

### 限制

- RecurringMeetingQuery 的 filters/sortBy 未实现（仅覆盖默认与空 filters；self 固定 `filters=%5B%5D`）；列表元素顺序未在多于一条夹具上验证。
- 会议 occurrence 子端点（upcoming/past/cancelled/open 及 occurrence init/delete）未实现：upcoming 的 20 条计算日程与 past 的时间判断依赖当前时间，未纳入持久录制；open/cancelled 夹具可读但未实现。
- 周期会议仅覆盖夹具 weekly/never 且 template 有 duration/notify、location 为空的分支；monthly_day/monthly_ordinal/monthly_weekday、iterations、specific_date end_date、location 非空以及非管理员可见但无编辑/删除权限时的链接裁剪未验证。
- 版本 projects/workspaces 成功路径仅记录管理员对夹具版本 1/2 的读取；非管理员可见版本时的项目集合、filters/sortBy 与导出参数未验证；实现按源码 Index 默认 ProjectQuery 可见项目语义，未复刻按版本过滤项目的专属逻辑。

### 录制与验证

- 脚本 `tools/reference/record_recurring_versions.py`；录制 `evidence/T04/reference/recurring_versions_run1/2` 共 40 用例（200 13 + 404 13 + 401 10 + 400 4），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/recurring_versions.rs`（2 个测试覆盖 40 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2bl. 空集合与不存在详情子集（第六十四批）

### 已实现

- `GET /api/v3/documents`：任意已认证用户返回空集合（夹具 documents=0）；默认 offset=1/pageSize=30，支持 pageSize/offset 与空 filters 参数，links 为 self/jumpTo/changeSize/previousByOffset/nextByOffset 且不带 `filters` 参数；匿名/无效令牌/过期会话 401；响应与错误均不携带 service-desc Link 头。`GET /api/v3/documents/{id}` 对有效 id 返回不带 Link 头的 404，对非数字 id 返回带 Link 头的 404。
- `GET /api/v3/projects/{id}/budgets`：项目可见性（id 或 identifier，404）后要求启用 `budgets` 模块并具备 `view_budgets` 权限（含管理员也需模块启用；否则 403）；返回空集合，self 为 `/api/v3/projects/{project_id}/budgets`，标准 Link 头。`GET /api/v3/budgets/{id}` 对有效 id 返回不带 Link 头的 404，非数字 id 带 Link 头 404。
- `GET /api/v3/principals/{id}/hourly_rates` 与 `/{rate_id}`：非数字 principal id 在鉴权前返回 400 `Bad request: id is invalid`；可见 Principal 后要求 `principal == current_user` 或任一项目启用 `costs` 模块且具备 `view_hourly_rates`（管理员通过，成员仅本人 principal5 通过），否则通用 404；返回空集合 self `/api/v3/principals/{principal_id}/hourly_rates`，标准 Link 头；费率详情夹具 rates=0 仅 404 路径。
- `GET /api/v3/sprints`：任意已认证用户返回空集合，默认 pageSize=20/offset=1，links 为 collection_links 并固定带 `filters=%5B%5D`（self 指向 `/api/v3/sprints?...`），无 service-desc Link 头；`GET /api/v3/sprints/{id}` 有效 id 无 Link 头 404、非数字 id 带 Link 头 404。`GET /api/v3/projects/{id}/sprints`：项目可见后要求启用 `backlogs` 模块并具备 `view_sprints`（管理员同样受模块约束；demo-project/project3 返回 403，project2 管理员 200 空集合且 self 仍指向全局 `/api/v3/sprints?filters=[]...`），标准 Link 头。
- `GET /api/v3/work_packages/{id}/file_links`：按工作包可见性返回（不可见/缺失使用工作包专用 404 文案；共享工作包 WP38 对共享成员可读）；默认 pageSize=30/offset=1，links 不带 filters 参数，支持 pageSize/offset 与空 filters 参数，标准 Link 头。`GET /api/v3/file_links/{id}` 有效 id 无 Link 头 404、非数字 id 带 Link 头 404。
- 新增 `SimplePageView`、`fixed_page_window`、`project_module_permission`、无 filters 的 collection links 构造器与通用分页空集合 HAL。

### 限制

- 夹具 documents/budgets/rates/sprints/storages/file_links 均为空：上述列表端点仅实现空集合输出（total=0/count=0/elements=[]），非空元素表示器、关联可见性计数与写入未实现/未验证。
- DocumentQuery 的 filters/sortBy 参数校验未实现（仅覆盖默认、空 filters 与 pageSize/offset）；file_links 的 ParamsToQueryService 过滤器校验、同步状态与 origin status 未实现（仅空 filters 与分页）。
- Budget 详情、hourly rate 详情、Sprint 详情、file link 详情仅覆盖 404/鉴权/非数字 id 与 Link 头差异；非空资源表示未实现。
- Sprint 的筛选/排序与多 sprint 顺序、ProjectQuery 中 portfolio/program/versions 等其余工作区类型端点未纳入本批；`/api/v3/portfolios`、`/api/v3/programs`、principals 其他子资源仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_empty_misc.py`；录制 `evidence/T04/reference/empty_misc_run1/2` 共 85 用例（200 19 + 404 31 + 401 29 + 403 5 + 400 1），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/empty_misc.rs`（2 个测试覆盖 85 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2bm. 工作区列表与补充不存在详情（第六十五批）

### 已实现

- `GET /api/v3/portfolios` 与 `GET /api/v3/programs`：任意已认证用户可读；分别按 Project.portfolio / Project.program scope 叠加 ProjectQuery 默认可见项目分页（实现新增 `ProjectListFilter::WorkspaceType`）；夹具无对应工作区故返回空集合，pageSize/offset 与空 filters 生效，collection links 沿用项目列表路径与格式（self 为 `/api/v3/projects?filters=%5B%5D&offset=...&pageSize=...`，带 `/projects.csv`/`/projects.xls` representations），标准 Link 头；成员/共享/outsider/session 成员空集合 200，匿名/无效令牌/过期会话 401。
- `GET /api/v3/portfolios/{id}` 与 `GET /api/v3/programs/{id}`：任意已认证用户对有效/非数字 id 均返回通用 404（标准 Link 头），匿名 401；夹具无 portfolio/program 项目，非空 Project 详情表示未实现。
- `GET /api/v3/custom_actions/{id}`：先校验任一工作包项目 `edit_work_packages` 权限（模块 work_package_tracking 感知）：管理员通过权限后因夹具表为空返回 404（非数字 id 同样 404）；无权限成员返回 403 MissingPermission；匿名 401。
- `GET /api/v3/notifications/{notification_id}/details/{id}`、`GET /api/v3/attachments/{id}/uploaded`、`GET /api/v3/users/{id}/schema`：已认证后对夹具返回通用 404（含非数字/缺失 id），匿名/无效令牌 401；标准 Link 头。
- `GET /api/v3/posts/{id}/attachments`：非数字 post id 在鉴权前返回 400 `Bad request: id is invalid`（带 Link 头）；有效 id 已认证后返回通用 404（夹具 posts 为空），401 路径一致。

### 限制

- 夹具 projects 的 `workspace_type` 全为 `project`：portfolios/programs 仅验证空分页集合与链接格式，非空工作区元素表示、filters/sortBy 细化与详情项目 Show 未验证/未实现。
- custom_actions 夹具为空：仅验证权限与 404，非空 CustomAction 表示与 execute 写接口未实现；权限检查按项目级 `edit_work_packages` + `work_package_tracking` 模块近似，未覆盖仅通过工作包实体共享获得编辑权限的用户。
- notifications details、attachment uploaded、users/{id}/schema、posts attachments 仅在空夹具上验证 404 与鉴权/解析路径，非空资源表示未实现。
- 工作包 schema 单条/集合、工作包列表与查询结果、grids/attachments 详情、项目查询默认与 schemas 等大型端点仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_portfolios_misc.py`；录制 `evidence/T04/reference/portfolios_misc_run1/2` 共 55 用例（200 14 + 404 19 + 401 20 + 403 1 + 400 1），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/portfolios_misc.rs`（2 个测试覆盖 55 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2bn. 存储/文件链接周边与补充读取（第六十六批）

### 已实现

- `GET /api/v3/project_storages` 与 `GET /api/v3/storages`：任意已认证用户返回空集合（夹具 storages/project_storages=0），self 分别为 `/api/v3/project_storages?filters=%5B%5D&offset=1&pageSize=20`（支持分页参数）与 `/api/v3/storages?filters=%5B%5D`；模块有效路由的成功/鉴权错误均不携带 service-desc Link 头。
- `GET /api/v3/project_storages/{id}`、`/project_storages/{id}/open`、`GET /api/v3/storages/{storage_id}`、`/storages/{storage_id}/files`、`/storages/{storage_id}/files/{file_id}`、`/storages/{storage_id}/open`：已认证后夹具返回 404；有效数字 id 的 404 不带 Link 头；非数字 project_storage/storage id 返回带 Link 头的 404。
- `GET /api/v3/file_links/{id}/download` 与 `/file_links/{id}/open`：夹具 file_links=0 时有效 id 返回不带 Link 头的 404；非数字 id 返回 400 `Bad request: file_link_id is invalid`（不带 Link 头）；匿名/无效令牌/过期会话 401（无 Link 头/短路响应）。
- `GET /api/v3/capabilities/{id}`：标准鉴权后对夹具任意 id（含非数字）返回带 Link 头的通用 404；匿名 401。
- `GET /api/v3/work_packages/{id}/activities_emoji_reactions`：按工作包可见性（不可见/缺失使用工作包专用 404 文案；共享工作包 WP38 对共享成员可读）返回空集合，self 为 `/api/v3/work_packages/{id}/activities_emoji_reactions`，标准 Link 头。
- `GET /api/v3/versions/schema`：按上游 v18.0.2 录制，已认证/匿名/无效令牌/过期会话均返回 403 MissingPermission（标准带 Link 头），本批按录制行为实现。

### 限制

- storages/project_storages/file_links 夹具均为空：列表仅空集合、详情/打开/下载/文件列表仅 404/鉴权/解析路径，非空元素表示、真实存储适配器后端与 303 重定向未实现/未验证。
- `project_storages` 列表的 filters/sortBy 校验、分页 links（jumpTo/changeSize 等）与 `storages` 列表分页参数未录制/未实现。
- capabilities 仅覆盖未知 id 404；非空 Capability 表示与权限上下文未实现。
- work_packages/{id}/activities_emoji_reactions 夹具无日志表情回应，仅空集合与可见性验证；非空分组表示未实现。
- versions/schema 仅覆盖录制到的 403 行为，未实现 Version schema 非 403 成功响应；工作包 schema 单条/集合、工作包列表与查询结果、grids/attachments 详情等大型端点仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_storages_misc.py`；录制 `evidence/T04/reference/storages_misc_run1/2` 共 84 用例（404 33 + 401 30 + 200 12 + 403 8 + 400 1），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/storages_misc.rs`（2 个测试覆盖 84 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2bo. 仓库详情与工作包仓库子资源（第六十七批）

### 已实现

- `GET /api/v3/repository_branches/{id}`、`/repository_commits/{id}`、`/repository_issues/{id}`、`/repository_merge_requests/{id}`、`/repository_pipelines/{id}`：任意已认证用户读取；夹具仓库条目均为 0，有效数字 id 返回 404 且不携带 service-desc Link 头；非数字 id 返回标准 404（带 Link 头）；匿名/无效令牌/过期会话 401（无 Link 头或短路响应）。
- `GET /api/v3/repository_merge_requests/{id}/repository_pipelines`：同样已认证后返回 404（无 Link 头），但非数字 id 返回 400 `Bad request: id is invalid`（无 Link 头）。
- `GET /api/v3/work_packages/{id}/repository_branches`、`/repository_commits`、`/repository_issues`、`/repository_merge_requests`：标准鉴权与工作包可见性优先（不可见/缺失返回工作包专用 404 文案；共享工作包 WP38 对共享成员可见），随后校验项目启用 `repository` 模块且具备 `show_repository_content` 权限（夹具所有项目未启用该模块，管理员也返回 403 MissingPermission；共享成员在 WP38 亦 403）；标准 Link 头。
- 新增 service `work_package_repository_subresource_view`；权限允许分支返回空集合占位（夹具未触发，见限制）。

### 限制

- 夹具 repositories 相关表（repository_branches/commits/issues/merge_requests/pipelines）均为空：五个全局详情端点仅验证 404/400/鉴权路径，非空 Branch/Commit/Issue/MergeRequest/Pipeline 表示器、作者嵌入、项目链接与过滤/排序/分页未实现/未验证。
- 工作包四个仓库子资源在夹具中全部被模块权限拦截（403），成功空集合分支未获录制验证；模块启用后的真实集合表示未实现。
- 工作包 schema 单条/集合、工作包列表与项目查询结果、grids/attachments 详情、queries default/schema 等大型端点仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_repositories.py`；录制 `evidence/T04/reference/repositories_run1/2` 共 84 用例（404 41 + 401 30 + 403 12 + 400 1），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/repositories.rs`（2 个测试覆盖 84 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2bp. 单个工作包 Schema（第六十八批）

### 已实现

- `GET /api/v3/work_packages/schemas/{project}-{type}`：标准鉴权后解析数字 project/type；项目须存在、类型须存在且用户在该项目具备 `view_work_packages`（模块 `work_package_tracking` 感知，支持项目角色与实体工作包共享授权；成员可读 project3 schema，共享成员可读 3-* schema，其余 404）；格式非法、缺失项目/类型、无权限均返回通用 404；匿名/无效令牌/过期会话 401。
- Schema 响应按项目模块组合选择模板：`backlogs` → Backlogs 模板；`costs`+`budgets` → CostsBudgets 模板；其他 → Base 模板；按类型选择普通/里程碑（`types.is_milestone`）/Epic(type id 5)/User story(6)/Bug(7) 变体（共 15 套 v18.0.2 录制模板生成于 `crates/web/src/wp_schema_bodies.rs`），self 链接按规范化 `{project_id}-{type_id}` 输出；成功响应 `cache-control: no-cache` 且带标准 service-desc Link 头。
- 非编辑者转换（编辑权限 = 管理员或项目 `edit_work_packages`）：顶层 schema 属性除 `remainingTime`、`parent` 外 `writable` 全部改为 false；Epic/User story 的嵌入式子查询 Group 去除 `star`/`updateImmediately`/`updateOrderedWorkPackages`/`delete` 链接，并在无 backlogs 模块 `view_sprints` 权限时移除 `sprint` 列与 sprint 排序项。已验证成员/共享/会话成员在 project3 的普通、里程碑、Epic、User story、Bug 响应逐字节一致。
- 新增仓储方法 `project_exists`、`user_has_work_package_permission_in_project` 与 `SchemaProfile`/`SchemaTypeKind`/`WorkPackageSchemaView`。

### 限制

- 模板基于夹具 v18.0.2 静态属性集合与夹具配置：未实现自定义字段注入、项目/类型创建的行级表单配置变更、Backlogs+Costs/Budgets 组合模块、仅启用 costs 或 budgets 的组合，以及非管理员在 costs/budgets 项目时 `spentTime`/`laborCosts`/`budget`/`projectPhase` 的按权限显示隐藏。
- 类型变体按夹具固定映射 type id 5/6/7 与 `is_milestone`；其他类型变体配置、嵌入式子查询内容随查询配置变化未覆盖；非编辑者转换对 Epic/User story 查询链接与 sprint 列的裁剪基于夹具权限组合，非编辑者具备 query 编辑或 `view_sprints` 权限的组合未验证（夹具 project1/2 对非管理员均 404）。
- ETag 响应头未实现（录制未纳入）；工作包 schema 集合已在第七十六批覆盖夹具 filters 路径，动态 schema 依赖（自定义字段/类型变体配置）未实现。

### 录制与验证

- 脚本 `tools/reference/record_work_package_schemas.py`；录制 `evidence/T04/reference/work_package_schemas_run1/2` 共 39 用例（200 25 + 404 11 + 401 3），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_schemas.rs`（2 个测试覆盖 39 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2bq. 项目查询详情与非空结果（第六十九批）

### 已实现

- `GET /api/v3/queries/{id}` 项目查询 3–28：在原有全局查询 1/2 基础上支持项目嵌入（`_embedded.project` 按 `project_hal_inner(..., false)` 输出）、`_embedded.groupBy` 元数据、过滤器参数编码与结果集合。
- 查询执行（应用层 + 存储层 `query_work_package_ids`）：按工作包可见性、项目范围（含 `include_subprojects` 递归项目树）、过滤器与排序生成结果 ID；已覆盖夹具查询使用的过滤器：`status_id` 操作符 `o`（`statuses.category <> 'closed'`）与 `=`、`type_id`、`assigned_to_id`、`target_version_id`（`work_package_versions.kind = 'target'`）、`parent`（含 `{id}` 模板值结果为空）、`manual_sort` 操作符 `ow`（`ordered_work_packages.query_id`）；排序覆盖默认 `wp.id DESC`、`id`、`status`（`statuses.position ASC, wp.id DESC`）与 `manualSorting`（`ordered_work_packages.position ASC NULLS LAST, wp.id ASC`）；支持 `group_by=status` 状态分组。
- 结果表示：`WorkPackageCollection` 含 `total/count`（`groups` 仅在分组结果非空时输出）、`pageSize`（含 `manualSorting` 排序的查询为 250 且结果链接在 `pageSize` 后追加 `query_id`，其余为 20）、`offset=1`；元素复用 `work_package_hal(..., false)`；非空结果时 `_embedded.schemas` 按元素 `(project_id, type_id)` 首次出现顺序去重生成原始 schema 集合（`_links.self` 的 `filters` 为 Ruby Hash inspect 风格并经 `encode_query_component` 编码），并在结果 `_links` 的 `createWorkPackageImmediate` 与 `representations` 之间输出 `schemas` 链接（空结果时两者均省略）；导出链接在项目查询下使用 `/projects/{identifier}/work_packages.{pdf|xls|csv|atom}` 并携带结果参数。
- 通用修复与补充：工作包描述 Markdown 支持任务列表（`*   [ ] ...` → `ul.op-uc-list_task-list / li.op-uc-list--item / disabled checkbox`）；`observedInVersions` 读取修正为 `work_package_versions.kind='observed_in'`；`storyPoints` 整数值序列化为整数；`children` 链接顺序改为 PostgreSQL 物理堆顺序（`ctid`）以匹配上游无序关联；`QueryDetailView` 增加 `project/result_*` 字段并保持 `view_detail` 不嵌入结果。

### 限制

- 项目查询仅覆盖夹具 26 条查询（3–28）实际用到的过滤器/排序/分组子集：其他已注册查询过滤器（日期、优先级、版本多值、自定义字段等）、多列排序与其余 `group_by`、查询请求参数覆盖（`filters`/`sortBy`/`pageSize`/`offset`/`columns` 等 URL 参数）未实现/未验证。
- 仅验证管理员成功路径；成员/分享/无权限用户对项目查询均为 404（已录制 query 3/17），非管理员通过项目查询获得非空结果、公开查询与查询所有者等分支未验证；分页仅 `offset=1`，`total` 为当前页上限内的结果数。
- 结果 schema 复用第六十八批静态模板（自定义字段与动态配置未覆盖）；非编辑者 schema 转换未在项目查询结果中验证（录制仅管理员）。
- `views/{id}` 详情保持不嵌入查询结果；项目查询的写路径（star/unstar/update/order/delete）未实现。

### 录制与验证

- 脚本 `tools/reference/record_project_queries.py`；录制 `evidence/T04/reference/project_queries_run1/2` 共 37 用例（200 26 + 404 8 + 401 3），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/project_queries.rs`（2 个测试覆盖 37 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2br. 工作包列表与关联候选（第七十批）

### 已实现

- `GET /api/v3/work_packages`、`GET /api/v3/workspaces/{id}/work_packages`（支持数字 id 与项目 identifier；不可见项目/项目权限不足返回通用 404 或 MissingPermission）与 `GET /api/v3/work_packages/{id}/available_relation_candidates`。
- 默认查询语义：默认过滤器 `status o values [""]`、默认排序 `[["id","asc"]]`、`includeSubprojects=true`、`showHierarchies=true`、`showSums=false`；显式 `filters` 参数（含 `[]`）替代默认过滤器；`filters` 支持 `status`（`o`/`=`）、`type`（`=`）、`assignee`（`=`）、`targetVersion`（`=`）、`parent`（`=`）、`relatable`（`relates`）、`typeahead`（`**`）；`sortBy` 支持最多 3 列排序（`id`、`status`，另识别 `manualSorting` 列名）；分页支持 `offset`（页码）、`pageSize`（默认 20；关联候选默认 10；`0` 返回空元素、`-1` 与超过 1000 截断为 1000）。
- 结果表示 `WorkPackageCollection`：先按完整可见结果集计算 `total` 再分页；元素复用 `work_package_hal(..., false)`；非空结果按 `(project_id,type_id)` 首次出现顺序嵌入 `schemas` 原始 JSON 集合及结果 `schemas` 链接（空结果省略）；链接顺序为 `self,jumpTo,changeSize,[previousByOffset],[nextByOffset],[sumsSchema],editWorkPackage,createWorkPackage,createWorkPackageImmediate,schemas,representations`；`self` 使用请求解析后的页码与页大小，`jumpTo`/`changeSize` 为模板链接，导出链接按项目/全局使用 `/projects/{identifier}/work_packages.{pdf|xls|csv|atom}` 或 `/work_packages...`，仅在用户具备 `export_work_packages` 权限时输出。
- 权限与链接裁剪：全局列表要求用户有任意可见工作包（无权限 403 MissingPermission，匿名/无效令牌 401，过期会话 401 plain）；工作区列表先按可见项目解析（不可见/不存在/非法 id 404），再校验项目内 `view_work_packages`；`editWorkPackage`/`createWorkPackage`/`representations` 分别按工作包编辑权限、项目/任意项目 `add_work_packages`（模块 work_package_tracking）与工作包导出权限（含实体工作包分享角色）输出，已验证 admin、Reader 成员、Work package viewer 分享用户与无权限用户差异。
- `available_relation_candidates`：先按工作包可见性解析目标 WP（不存在/不可见/非数字均为 WP NotFound 文案 404）；固定追加 `relatable` 过滤器（默认 `type=relates`，值目标 WP id），`query` 参数追加 `typeahead`（`**`）过滤器，按用户过滤器→typeahead→relatable 顺序输出；空白 `query` 返回 400 InvalidQuery `Autocomplete can't be blank.`。`relates` 语义排除自身、直接关系两端、父工作包与子工作包（夹具跨项目关系开启）；`typeahead` 按空白分词，对 subject、项目名、类型名、状态名、状态类别英文名与数字 id 子串做大小写不敏感匹配。
- 查询引擎扩展：存储层 `query_work_package_ids` 支持多列排序、无 limit 全量 ID、relatable 与 typeahead 条件；新增 `user_has_work_package_permission_in_any_project`；应用层新增 `WorkPackageCollectionView/Params` 与 `work_package_collection_view`/`available_relation_candidates_view`，查询详情复用同一存储查询。
- 验证脚本修正：`tools/verify_t04.sh` 的测试发现由手写 72 个目标改为遍历 `crates/compat-tests/tests/*.rs` 全部测试文件（覆盖此前遗漏的 9 个目标），并从被忽略的 `.data/fixture_database_url` 导出只读夹具库 DS；`project_queries.rs` 与本批测试不再内嵌或打印数据库口令。

### 限制

- `showSums=true` 未实现 `totalSums` 计算（仅输出 `sumsSchema` 链接占位，未录制）；`columns`/`groupBy`/`highlightedAttributes`/`timestamps`/`select`/`valid_subset` 等查询参数未实现；`sortBy` 仅支持 `id`/`status`（及查询详情使用的 `manualSorting`），其他排序列返回 400；除 status 非法操作符与空 typeahead 外，其他查询参数错误文案未逐字节验证。
- `relatable` 仅实现 `relates` 操作符；`blocks`/`blocked`/`follows`/`precedes`/`parent`/`children`/`duplicates` 等递归 CTE 关系候选语义未实现（当前返回 400 并登记限制），跨项目关系按夹具设置 `cross_project_work_package_relations=true` 处理。
- `typeahead` 为 Contains 风格近似实现：未实现语义标识符别名/`#` 前缀/sequence_number 分支与本地化状态类别名；非管理员/公开项目内置角色组合、更多状态类别文案未验证。
- 项目层级 `include_subprojects` 的递归项目树未在夹具（无父子项目）中实测；`workspaces/{id}` 仅验证数字 id 与 identifier 的 GET 列表；项目可见但缺少 view_work_packages 的 403 分支未录制。
- 关联候选端点未录制用户自定义 `filters` 参数，未实现/未验证除 `relates` 外的 `type` 值；列表/候选端点写操作（创建、导出内容字节）不在本批范围。

### 录制与验证

- 脚本 `tools/reference/record_work_package_collections.py`；录制 `evidence/T04/reference/work_package_collections_run1/2` 共 62 用例（200 43 + 404 10 + 401 6 + 400 2 + 403 1），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_collections.rs`（2 个测试覆盖 62 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2bs. 默认查询（第七十一批）

### 已实现

- `GET /api/v3/queries/default` 与 `GET /api/v3/workspaces/{id}/queries/default`（支持数字 id 与项目 identifier）：鉴权/项目可见性与工作区权限语义同工作包列表面板（全局无可见工作包 403 MissingPermission，匿名/无效令牌 401，过期会话 401 plain；工作区不可见/不存在/非法 id 404）。
- 默认 Query 表示：`_type:"Query"`、`starred:false`、`createdAt:null`、`updatedAt:null`、默认过滤器 `status o`（HAL values 为空）、`includeSubprojects/showHierarchies/sums` 反映应用后的默认查询或参数、`public:false`、`hidden:true`、`timelineVisible:false`、`timelineZoomLevel:"auto"`、`timelineLabels:{}`、`timestamps:["PT0S"]`、`highlightingMode:"inline"`；全局默认列为 id/subject/type/status/assignee/priority/project，工作区默认列去掉 project；高亮列固定 status/priority/dueDate。
- Query 链接：`self` 指向默认查询路径并按字母序附加已提供的请求参数（`filters/includeSubprojects/offset/pageSize/showHierarchies/showSums/sortBy`，排除 `valid_subset`）；`project` 全局为 `{href:null}`、工作区为 `/api/v3/projects/{id}` 与项目标题；`results` 与嵌入集合 `self` 一致；`schema` 全局 `/api/v3/queries/schema`、工作区 `/api/v3/workspaces/{identifier}/queries/schema`；`update` 固定 `/api/v3/queries/form`；`updateImmediately`/`updateOrderedWorkPackages` 按 `save_queries` 权限（项目级或任意项目；管理员/Reader 成员有，仅实体工作包分享用户无）输出；`user/sortBy/groupBy/columns/highlightedAttributes` 与查询详情结构一致。
- 嵌入表示：工作区查询嵌入完整 `project`（`project_hal_inner(..., false)`）后接 `user/sortBy/columns/highlightedAttributes/results`；`results` 复用第七十批 `WorkPackageCollectionHal`（默认 `offset=1`、`pageSize=20`，含分页链接、权限裁剪的 edit/create/export 链接、schemas 原始 JSON 集合与 representations）；全局默认查询同样复用集合查询引擎（已验证 admin/member/share 可见结果与链接差异）。
- 过滤与排序参数：复用第七十批查询参数解析，支持 `filters`（含 `[]` 覆盖默认过滤器）、`sortBy`（id/status 多列）、`offset`/`pageSize`；查询级 `filters` HAL 由应用后的过滤器 JSON 生成，按 `status o`（空值）/`status =`（状态链接与标题）等输出 operator 标题与值链接；工作区过滤与排序参数已验证。
- 权限常量补充 `save_queries` 以支持项目级默认查询创建/排序链接判断。

### 限制

- `valid_subset=true` 未实现（上游会规范化过滤器 values 并在结果参数中附加 `highlightedAttributes`，未录制）；`showSums=true` 未实现 `totalSums`；`columns`/`groupBy`/`highlightedAttributes`/`timestamps`/`select` 等默认查询 URL 参数未实现，默认列与高亮列固定为夹具配置。
- 查询参数错误/边界（非法 JSON、非法操作符、其他过滤器如 type/assignee/targetVersion/parent/relatable）未录制默认查询；默认 Query 过滤 HAL 的类型名与值链接仅验证 status `o`/`=`。
- `self` 链接只回显上述已支持请求参数，未知参数与 `valid_subset` 被忽略；`queries/{id}` 写路径（创建/更新/删除/star/unstar/order）与 `queries/schema`、`filter_instance_schemas` 集合/单条 schema 端点仍未实现。
- 工作区默认查询的级别链接/权限依赖项目级 `save_queries`；公开项目内置角色组合与项目层级未在夹具验证。

### 录制与验证

- 脚本 `tools/reference/record_query_defaults.py`；录制 `evidence/T04/reference/query_defaults_run1/2` 共 29 用例（200 19 + 401 4 + 403 1 + 404 5），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/query_defaults.rs`（2 个测试覆盖 29 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2bt. 工作包合计与合计 Schema（第七十二批）

### 已实现

- `GET /api/v3/work_packages/schemas/sums`：复核并纳入录制（静态 946 字节 schema，含 estimatedTime/storyPoints/remainingTime/percentageDone/overallCosts/laborCosts/materialCosts 与 `{self}` 链接）；授权需任意可见工作包（admin/member/share 200，无权限 outsider 404 NotFound，匿名/无效令牌 401 HAL，过期会话 401 plain）。
- `showSums=true` 支持覆盖工作包全局列表、工作区列表、关联候选以及默认查询嵌入结果：结果集合顶层在 `offset` 与 `_embedded` 之间插入 `totalSums`，基于全部过滤/可见结果（分页切片前，越界页/`pageSize=0`/空结果仍输出）聚合；默认查询顶层 `sums` 字段随参数为 true，`totalSums` 位于其嵌入 `results` 集合内（Query 顶层本身无 totalSums）。
- `totalSums` 字段顺序与口径：`estimatedTime` 仅在工时合计非空时输出（复用 ISO 时长格式化，24 小时/天，如 `P10DT16H`/`P11D`）；`storyPoints`（整数合计或 null）、`percentageDone`（按 `SUM(estimated_hours)`/`SUM(remaining_hours)` 复刻上游加权 CASE：无工时/<=0 为 null，remaining<=0 为 100，<=1% 为 99，>=estimated 为 0，>=99% 为 1，否则 `round((1-remaining/estimated)*100)`）、`remainingTime`（合计或 null）；`overallCosts`/`laborCosts`/`materialCosts` 在全局查询或项目启用 costs 模块时输出，按 `costs_currency_format`/`costs_currency` 设置格式化（夹具为 `0.00 €`），未启用 costs 的项目省略该三字段。
- 新增仓储方法 `work_package_sums(ids)`（按过滤结果 ID 聚合 estimated_hours/remaining_hours/story_points）与 `cost_currency_settings()`；应用层新增 `WorkPackageAggregate`/`WorkPackageSumsView` 与加权完成率/货币格式化辅助；Web 层新增 `WorkPackageSumsHal` 并接入 `WorkPackageCollectionHal`（默认查询嵌入结果复用同一集合表示）。

### 限制

- 费用合计固定输出零值（夹具无 time_entries/budgets/成本记录）；未实现真实 labor/material/overall 成本聚合与其他 `costs_currency_format` 变体（如 `%u%n` 已按替换实现但未录制验证）。
- 仅实现非分组 totalSums；`groupBy` 分组合计（all_group_sums）、自定义可合计字段、`work_package_done_ratio=status`/`simple_average` 模式未实现/未验证；默认查询与集合的 sums 仅在夹具 24 条录制组合（含 costs/backlogs/无模块项目、admin/member/share）验证。
- 查询详情 `queries/{id}` 的 QueryResults 仍未输出 totalSums（查询 3–28 的 `sums` 均为 false）；`columns`/`groupBy` 等参数仍不支持。

### 录制与验证

- 脚本 `tools/reference/record_work_package_sums.py`；录制 `evidence/T04/reference/work_package_sums_run1/2` 共 24 用例（200 20 + 401 3 + 404 1），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_sums.rs`（2 个测试覆盖 24 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2bu. 查询列表（第七十三批）

### 已实现

- `GET /api/v3/queries`：无分页集合 `_type:"Collection"`、`total`/`count`、`_embedded.elements`、`_links.self=/api/v3/queries`；元素按 `id DESC` 排序（夹具 1–28 共 28 条）。
- 权限与可见范围：鉴权同现有链路（匿名/无效令牌 401 HAL，过期会话 401 plain）；任意可见工作包校验（无权限 outsider 403 MissingPermission）。管理员可见全部查询；非管理员按 `Query.visible` 语义筛选（本人或公开查询且所属项目具备 `view_work_packages`，另含全局本人/公开查询分支；夹具 member/share 返回空集合，已录制）。
- 元素复用现有 `query_detail_hal(..., embed_embedded=false)`：不含 `_embedded`，其余字段与 `GET /api/v3/queries/{id}` 完全一致（filters/links/results/star-or-unstar/delete/user/sortBy/groupBy/columns/highlightedAttributes；查询 1–28 与既有详情录制逐字段一致）；`build_query_detail_view_inner(..., load_results=false)` 跳过结果集执行与项目嵌入，仅构造列表所需元数据。
- 存储层新增 `list_visible_queries(viewer)`（复用查询记录字段与 `project_permission_visibility_clause`/`user_has_view_work_packages_in_any_project` 可见性判定）。

### 限制

- 集合为不分页契约，未实现 `pageSize`/`offset`；`Queries::Queries::QueryQuery` 的 filters/sortBy/groupBy 参数未实现（当前 handler 忽略请求参数，仅录制默认列表）。
- 非管理员非空可见查询（本人私有查询、项目内公开查询、全局公开查询）与管理员隐藏/删除/星标权限组合未在夹具验证；share 用户仅实体工作包分享时的项目可见性按项目级权限近似处理。
- 列表元素的 `valid_subset!` 规范化仅通过夹具 28 条查询与既有详情输出一致间接验证；查询写操作（创建/更新/删除/star/unstar/order）未实现。

### 录制与验证

- 脚本 `tools/reference/record_query_lists.py`；录制 `evidence/T04/reference/query_lists_run1/2` 共 8 用例（200 4 + 401 3 + 403 1），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/query_lists.rs`（2 个测试覆盖 8 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2bv. 查询与筛选 Schema（第七十四批）

### 已实现

- `GET /api/v3/queries/filter_instance_schemas` 与 `GET /api/v3/workspaces/{id}/queries/filter_instance_schemas`（支持数字 id 与 identifier）：无分页 `Collection`；集合 `_links.self` 为请求上下文路径（workspace 规范化数字 id），元素 `_links.self` 恒指向全局 `{api_root}/queries/filter_instance_schemas/{id}`；元素来自 v18.0.2 录制生成的 53 套过滤器模板（50 个基础过滤器 + category/budget/sharedWithMe，`@API_ROOT@` 占位），按权限/模块/共享上下文筛选并保持上游顺序（category 位于 author 后、budget 位于末尾，sharedWithUser/sharedWithMe、backlogs、type/isMilestone、projectPhaseDefinition、FilterForWpMixin 类按条件启停）。
- `GET /api/v3/queries/filter_instance_schemas/{id}`：保留既有权能的 status/assignee/priority HAL 结构；其余过滤器（如 type/parent/manualSort/sprint/projectPhaseDefinition/requires/label/subjectOr/sharedWithMe/sharedWithUser 等）输出录制模板；未知 ID 返回 404；category 与 budget 复现上游无项目上下文时的 500 `InternalServerError` HAL（含 `link` 服务描述头）。
- `GET /api/v3/queries/schema` 与 `GET /api/v3/workspaces/{id}/queries/schema`：外层为 v18.0.2 录制模板，动态替换 `public.writable`（是否具备 `manage_public_queries`）、`_links.self`、`filters._links.allowedValuesSchemas.href` 与 `_embedded.filtersSchemas`（复用同一过滤器集合；workspace 的 schema 与 filter schemas 链接使用数字 project id，identifier 请求与数字 id 响应逐字节一致）。
- 权限与鉴权：全局端点在无任意可见工作包时返回 403 MissingPermission（outwarder/匿名/无效令牌/过期会话分支已录制）；工作区端点复用项目可见性 404、`view_work_packages` 403 与认证 401/过期会话 plain 401。`PROJECT_PERMISSION_NAMES` 增加 `view_shared_work_packages`、`manage_public_queries`；存储层新增 `user_has_visible_work_package_in_project`、`user_has_work_package_share`。

### 限制

- 过滤器 schema 为夹具静态模板：自定义字段过滤器、动态选项值/操作符依赖值、`form_embedded`、权限对单条 schema 内容的影响与其他角色组合未实现/未验证；`category`/`budget` 单条端点固定复现上游 500，未验证其他上游上下文是否存在成功路径。
- 查询 schema 仅覆盖外层动态字段与 `filtersSchemas` 嵌入；查询写操作、schema 其他动态依赖、公开项目内置角色、Group/PlaceholderUser 分享主体与多项目共享组合未验证。
- 可用的过滤器集合按当前夹具的项目模块、类型/分类、共享成员数据与角色权限验证；未覆盖非活跃项目与更多权限组合。

### 录制与验证

- 脚本 `tools/reference/record_filter_query_schemas.py`；录制 `evidence/T04/reference/filter_query_schemas_run1/2` 共 66 用例（200 37 + 401 15 + 404 9 + 403 3 + 500 2），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/filter_query_schemas.rs`（2 个测试覆盖 66 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2bw. 网格与附件元数据（第七十五批）

### 已实现

- `GET /api/v3/grids`：任意已登录用户可访问；匿名/无效令牌 401 HAL、过期会话 401 plain。管理员返回夹具全部 7 个网格（id 降序 7–1），member/share/outsider 与会话成员返回空集合（total 0、count 0、pageSize 30、offset 1）。分页复刻上游页码偏移语义：默认 offset=1、pageSize=30；`offset<=0` 或非数字归一为 1，`pageSize<0` 归一为 1000，`pageSize=0`/非数字返回空元素且仍按 `offset*pageSize < total` 输出 `nextByOffset`；链接顺序 self/jumpTo/changeSize/previousByOffset/nextByOffset，`jumpTo`/`changeSize` 的模板化编码与上游逐字节一致。
- `GET /api/v3/grids/{id}`：管理员可读取夹具网格 1–7（Boards::Grid 1–5 与 Grids::Overview 6–7）；非管理员不可见时 404，未知/非数字/0 id 返回 404。响应包含名称（Overview 省略 name）、行列数、options、按 widget id 升序的 widgets（custom_text 富文本 raw/html、work_package_query filters、work_package_table queryId 等）、时间戳与链接（attachments/addAttachment/scope/self/updateImmediately/update/delete/project；Overview 无 delete）；列表内元素与详情响应逐字节一致。
- `GET /api/v3/grids/{id}/attachments`：复用网格可见性（不可见/不存在 404）；非数字 id 在鉴权前返回 400 `Bad request: id is invalid`（含 Link 头，匿名/无效令牌同样 400）；返回无分页 Collection，管理员 grids/1 为空、grids/6 与 grids/7 各含 1 个不含 `_embedded` 的 Attachment 元素（与附件详情去掉嵌入后一致），self 为 `/api/v3/grids/{id}/attachments`。
- `GET /api/v3/attachments/{id}`：按容器可见性判定（`Grids::Grid` 容器要求网格对查看者可见；无容器附件仅作者可见；夹具 2 个附件挂 grids/6、7，故仅管理员 200，member/share/outsider/会话成员 404；未知/非数字/0 返回 404；匿名/无效令牌 401、过期会话 401 plain）。响应 `_embedded.author`（完整 User 表示）与 `_embedded.container`（完整 Grid 表示，与网格详情一致），字段 `_type,id,fileName,fileSize,description,status,contentType,digest,createdAt`，链接 `self(title=fileName),author(title),container,staticDownloadLocation,downloadLocation,delete`。
- 权限与存储：`PROJECT_PERMISSION_NAMES` 增加 `show_board_views`、`manage_board_views` 并映射 `board_view` 模块；新增 `list_visible_grid_ids`（按 Grids::Overview/Boards::Grid/Grids::MyPage 规则裁剪）、`list_grid_attachment_ids`、`attachment_visible`。

### 限制

- 网格列表元素、网格详情、网格附件元素与附件详情为夹具静态模板（来自 v18.0.2 录制，含 custom_text Markdown 渲染后的 HTML 与绝对 base_url 链接，替换 API_ROOT/BASE_URL/WEB_ROOT 占位符）；其它网格、非夹具 widget 选项、custom_text 实时 Markdown/宏渲染、网格写操作以及附件上传/内容下载未实现/未验证。
- 网格可见性对 Boards::Grid 仅按 `board_view` 模块配合 `show_board_views`/`manage_board_views` 权限近似，未覆盖公开项目内置角色、Grids::MyPage 夹具样本、网格级共享和更多 grid 类型。
- 附件可见性仅覆盖 `Grids::Grid` 容器与无容器作者分支；WorkPackage/Wiki/Meeting 等容器附件、非空 description、不同 digest/状态、删除权限差异与 `/content` 下载未实现/未验证；嵌入 author/container 与 delete 链接为管理员夹具模板。

### 录制与验证

- 脚本 `tools/reference/record_grids_attachments.py`；录制 `evidence/T04/reference/grids_attachments_run1/2` 共 61 用例（200 26 + 404 21 + 401 12 + 400 2），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/grids_attachments.rs`（2 个测试覆盖 61 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2bx. 工作包 Schema 集合（第七十六批）

### 已实现

- `GET /api/v3/work_packages/schemas`：全局需要任一可见工作包（outsider 403 MissingPermission；匿名/无效令牌 401 HAL；过期会话 401 plain），鉴权先于 filters 校验（outsider/匿名缺 filters 仍为 403/401）。解析 `filters` JSON 仅取首个过滤器：缺失、空字符串、非法 JSON、缺少 `id`、`operator` 非 `=`、`values` 含不满足 `\d+-\d+` 模式的值返回 400 InvalidQuery（`The query parameter 'filters' is missing or malformed.`）；空数组、空对象、非数组 JSON（如 `123`）复现上游 500 InternalServerError；`values=[]` 返回 200 空集合。
- 合法 `project-type` 对按请求顺序保留并允许重复：仅保留查看者可见项目（admin 全部；member 按项目成员关系；share 按实体工作包共享所在项目）且类型存在的组合，缺失项目/类型对静默跳过；每个组合复用既有单条 schema 表示（CostsBudgets/Backlogs/Base × Normal/Milestone/Epic/UserStory/Bug 录制模板及非编辑者 `writable=false` 转换，元素 `_links.self` 为 `{api_root}/work_packages/schemas/{project}-{type}`），集合内元素与既有单条 schema 响应体逐字节一致。
- 响应为无分页 `Collection`（`_type,total,count,_embedded.elements,_links.self`）；`_links.self` 为 `{api_root}/work_packages/schemas?filters=<encode_query_component(decoded filters)>`（空格编码为 `+` 与上游 to_query 一致）；成功响应用 `max-age=0, private, must-revalidate`。

### 限制

- 集合授权复用全局可见工作包判定，元素生成复用 `work_package_schema_view`（项目可见 + 类型存在 + 项目 `view_work_packages` 权限）；项目可见但缺少 `view_work_packages` 权限时的上游输出、非活跃项目/停用类型与类型未启用组合未验证/未覆盖。
- schema 元素仍为夹具静态模板；自定义字段注入、类型变体配置变化、项目属性组动态变化、ETag 与实时权限差异未实现/未验证；`filters` 中非字符串 values、多过滤器组合与异常结构仅覆盖上述录制分支。
- 项目可见性沿用现有 `visible_project_detail_record` 近似 Project.visible；公开项目内置角色与匿名/成员组合的集合 schema 行为未单独录制。

### 录制与验证

- 脚本 `tools/reference/record_work_package_schema_collection.py`；录制 `evidence/T04/reference/work_package_schema_collection_run1/2` 共 33 用例（200 18 + 400 6 + 500 3 + 403 2 + 401 4），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_schema_collection.rs`（2 个测试覆盖 33 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2by. 工作包集合扩展过滤器（第七十七批）

### 已实现

- `GET /api/v3/work_packages`（及 `/api/v3/workspaces/{id}/work_packages`）：在既有 status/type/assignee/targetVersion/parent/manualSort/relatable/typeahead 基础上新增：
  - `id`（`=`/`!`）、`project`（`=`/`!`，值必须为查看者可见项目 ID）、`priority`（`=`/`!`）、`author`（`=`/`!`）；
  - `subject`、`description`（`~` 包含 / `!~` 不包含，ILIKE 大小写不敏感并转义 `%`/`_`/`\`）；
  - `version` 别名归一化为 `targetVersion` 并回写规范化 filters 到自链接；多个过滤器按 AND 组合。
- 错误语义：id/project/priority/author 非法值分别返回 400 `Id|Project|Priority|Author filter has invalid values.`；subject 非法操作符返回 400 `Subject Operator is not set to one of the allowed values.`；member 请求不可见项目（如 project 1）同样返回 400 `Project filter has invalid values.`；均为标准 InvalidQuery HAL 并携带 service-desc Link 头。
- 存储层 `QueryExecutionFilters` 增加 id/project/priority/author 包含与排除集合、subject/description 文本词项，并在 `query_work_package_ids` SQL 中追加条件；应用层归一化/解析与工作区、成员可见性路径复用既有链路。

### 限制

- 仅支持上述操作符：未实现列表空值操作符（`*`/`!*`）、subject/description 多值语义、`startDate`/`dueDate`/`createdAt`/`updatedAt` 日期区间过滤、responsible/category 等可选关系过滤与自定义字段过滤；错误文案仅覆盖录制分支；组合过滤仅覆盖 project+subject。
- 其余工作包集合参数（columns/groupBy/highlightedAttributes/timestamps 等）仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_work_package_filters.py`；录制 `evidence/T04/reference/work_package_filters_run1/2` 共 27 用例（200 21 + 400 6），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_filters.rs`（2 个测试覆盖 27 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2bz. 工作包集合分组与组内合计（第七十八批）

### 已实现

- `GET /api/v3/work_packages` 与 `/api/v3/workspaces/{id}/work_packages` 支持 `groupBy`（状态与负责人）：`status` 保持 `status`，`assignee`/`assignedTo`/`assigned_to` 归一化为 `assigned_to` 并回写自链接；非法分组列返回 400 `Can't group by: {value}`。
- 分组响应：顶层在 `count` 后、`pageSize` 前输出 `groups` 数组；每组包含 `value,count,[sums],_links` 与 `valueLink`（`{api_root}/statuses/{id}` 或 `{api_root}/users/{id}`，空负责人组为 `[{"href":null}]`）及 `groupBy` 链接（`/api/v3/queries/group_bys/status|assignee` 与标题 Status/Assignee）。
- 组内合计：`showSums=true` 时按组计算 WorkPackageSums（estimatedTime/storyPoints/percentageDone/remainingTime/overallCosts/laborCosts/materialCosts，沿用总合计的加权完成率、ISO 时长与费用零值/成本模块规则），并在集合设置 `sumsSchema` 链接。
- 分组排序与分页：过滤结果先按分组列排序（status 按 statuses.position ASC, id ASC；assigned_to 按 lastname/firstname/id ASC NULLS LAST）再按既有排序键排序；`groups` 统计基于分页前全量过滤结果，分页/空页/workspace 与 member 路径均保持一致。
- `groupBy` 存在且未显式提供 `showHierarchies` 时默认 `showHierarchies=false`；显式 `showHierarchies=true` 返回 400 `Display mode is mutually exclusive with group by 'status'. You cannot activate both.`（按归一化分组列文案）。
- 存储层新增 `work_package_group_aggregates(ids, group_by)` 分组聚合 SQL；应用层新增 `WorkPackageGroupView`/`WorkPackageGroupAggregate` 并扩展 `WorkPackageCollectionView` 的 `groups`/`group_by_param`；Web 层在集合链接中按 `filters,groupBy,includeSubprojects,offset,pageSize,showHierarchies,showSums,sortBy` 顺序输出参数。

### 限制

- 仅实现 `status` 与 `assignee` 分组；其他上游可分组的列（project/type/priority/author/responsible/category/version/labels/自定义字段等）未实现，会返回 400 `Can't group by: ...`，未录制其成功响应；同一 position 的状态分组并列顺序未单独验证。
- `columns[]`、`highlightedAttributes[]`、`timestamps`、`timelineVisible`、`valid_subset` 等其他集合参数以及分组自定义字段/成本真实聚合未实现/未验证；分组 `sums` 与总合计同样使用费用零值占位。
- 负责人分组仅验证夹具中的单个用户与空负责人值，Group/PlaceholderUser 主体、多用户排序与公开项目角色未验证。

### 录制与验证

- 脚本 `tools/reference/record_work_package_groups.py`；录制 `evidence/T04/reference/work_package_groups_run1/2` 共 14 用例（200 12 + 400 2），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_groups.rs`（2 个测试覆盖 14 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ca. 工作包集合列与高亮参数（第七十九批）

### 已实现

- `columns[]`（可重复参数）：从原始查询串按表单规则解码 `columns%5B%5D`；校验列名属于现有可查询列子集（id/type/subject/status/assignee/priority/startDate/dueDate/duration/storyPoints/sprint/position/percentageDone/manualSorting，支持 AR/大小写别名转换），规范化后按请求顺序回写集合链接；非法列返回 400 `Invalid query column: {raw}`。元素与 schemas 嵌入不受 columns 影响（与上游一致）。
- `highlightedAttributes[]`（可重复参数）：接受完整 href（如 `/api/v3/queries/columns/status`）或裸属性名，取末段并校验可高亮列子集（status/priority/dueDate）；链接中统一回写为 `{api_root}/queries/columns/{v3}` 的 URL 编码形式；非法属性返回 400 `Highlighted attributes Attribute(s) not highlightable: {Humanized}`。元素与 schemas 嵌入不受影响。
- 集合链接参数顺序复刻上游：`columns[]`（逐项）→ `filters` → `groupBy?` → `highlightedAttributes[]`（逐项）→ `includeSubprojects` → `offset` → `pageSize` → `showHierarchies` → `showSums` → `sortBy`，并同步用于 self/jumpTo/changeSize/previousByOffset/nextByOffset 与导出链接；支持与 filters/groupBy 组合、工作区路径与 member 路径。
- 请求处理：/api/v3/work_packages、/api/v3/workspaces/{id}/work_packages、/api/v3/work_packages/{id}/available_relation_candidates 通过 RawQuery 解析重复列/高亮参数；应用层新增 columns/highlighted_attributes 校验与规范化字段，Web 层链接构造接入对应参数。

### 限制

- 可校验的列集合与现有查询列元数据子集一致（14 列）；其余上游可用列会被判为 `Invalid query column`，默认列集合等价时省略 `columns[]` 的行为未实现（提供 columns[] 时总是回写）；非 `columns[]` 形式（`columns=`/`c=`/`column_names=`，上游为 500）未复刻，当前忽略；重复列与高亮项的顺序/去重语义未单独录制。
- 可高亮列仅覆盖 status/priority/dueDate；自定义字段列、其他列元数据扩展、`timestamps`、`timelineVisible`、`valid_subset` 等参数以及 query default 端点上的 columns/highlighted 参数未实现/未验证。
- 列与高亮参数只验证链接与校验语义，未验证上游对元素自定义字段展示或高亮渲染的影响（夹具元素/ schemas 字节一致）。

### 录制与验证

- 脚本 `tools/reference/record_work_package_columns.py`；录制 `evidence/T04/reference/work_package_columns_run1/2` 共 16 用例（200 13 + 400 3），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_columns.rs`（2 个测试覆盖 16 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cb. 工作包集合扩展分组列（第八十批）

### 已实现

- `groupBy` 新增列：`priority`、`type`、`project`、`author`、`responsible`、`category`（并保留既有 status/assignee）；分组参数在自链接中按 AR 名回写（`assignee`→`assigned_to`，其余同名）。
- 分组响应复用 `groups` 结构：value/count/[sums]/_links，`valueLink` 指向 `/priorities/{id}`、`/types/{id}`、`/projects/{id}`、`/users/{id}`（author/responsible 空值组 href 为 null）、`/categories/{id}`（空分类组 href null）；`groupBy` 链接路径使用 `/queries/group_bys/{v3}`，标题分别为 Priority/Type/Project/Author/Accountable/Category（responsible 标题为 Accountable）。
- 分组顺序与上游一致：priority 按 enumerations.position DESC, id ASC；type 按 types.position ASC, id ASC；project 按 LOWER(name) ASC, id ASC；author/responsible 按 users.lastname/firstname/id ASC NULLS LAST；category 按 LOWER(name) ASC NULLS LAST, id ASC NULLS LAST；成员列表先按分组顺序再按既有排序，分页前全量聚合。
- `showSums=true` 时各组使用既有 WorkPackageSums 规则生成 sums；存储层新增对应分组聚合 SQL 并扩展 `query_work_package_ids` 分组排序前缀；应用层分组名称/用户格式化（settings.user_format）与路径映射复用既有逻辑；工作区与 member 路径均支持（含空分类/空负责人/null 分类组）。

### 限制

- 仍不支持 `version`、`target_versions`、`observed_in_versions`、`labels` 及自定义字段等分组列（返回 400 `Can't group by: ...`）；多值分组键（数组值/逗号合并）未实现。
- author/responsible 仅验证夹具单个用户与空值组，Group/PlaceholderUser 主体与多用户排序未验证；category 仅覆盖空分类组（夹具分类数据未用于工作包），project 分组仅覆盖夹具 3 个有工作包项目；并列排序键的次序未单独验证。
- 此前记录的 columns[]/highlightedAttributes[] 子集、默认列省略、非括号 columns 参数（500）、timestamps/timelineVisible/valid_subset 与其他分组/过滤限制保持不变。

### 录制与验证

- 脚本 `tools/reference/record_work_package_groups_extra.py`；录制 `evidence/T04/reference/work_package_groups_extra_run1/2` 共 15 用例（200 15），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_groups_extra.rs`（2 个测试覆盖 15 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cc. 完整查询元数据注册表（第八十一批）

### 已实现

- 查询列元数据（53 项）：34 个属性/模块列（QueryColumn::Property，含 project/parent/author/responsible/updatedAt/category/targetVersions/observedInVersions/estimatedTime/remainingTime/spentTime/createdAt/sharedWithUsers/labels/manualSorting/typeahead/exactMatch/budget/materialCosts/laborCosts/overallCosts/storyPoints/position/semanticSimilarity 等）、7 个关系目标列（QueryColumn::RelationToType，按 `/api/v3/queries/columns/relationsToType{type_id}` 动态从 types 表读取名称并生成 `_links.type`）、11 个关系类型列（QueryColumn::RelationOfType，含 `relationType` 字段）与 1 个 RelationChild（`relationChild`）。
- 分组元数据 12 项：project/type/status/priority/author/assignee/responsible/category/targetVersions/observedInVersions/percentageDone/labels；操作符 51 项（含符号操作符路径编码与自链接编码，如 `<>d`→`%3C%3Ed`、`t-`、`^`→`%5E`）；过滤器 66 项（ancestor/assignee/assigneeOrGroup/attachmentContent/attachmentFileName/author/category/createdAt/percentageDone/dueDate/estimatedTime/memberOfGroup/id/priority/project/responsible/assignedToRole/sharedWithUser/sharedWithMe/startDate/status/subject/subprojectId/onlySubproject/type/updatedAt/version/targetVersion/observedInVersion/watcher/datesInterval/parent/关系过滤器/description/search/comment/subjectOr/manualSort/relatable/isMilestone/typeahead/duration/label/backlogBucket/backlogInbox/sprint/semanticSearch/budget/resourceManagementEnabled/fileLinkOrigin/storage/storageUrl/linkableToStorage/linkableToStorageUrl/bcfIssueAssociated 等）。
- 排序元数据 27 个可排序列 × asc/desc：columns 链接、direction URN/标题、`displayable` 标志（manualSorting/typeahead/exactMatch/semanticSimilarity 为 false，其余 true）；排序 ID 与自链接使用 v3 列名。
- 新增 `crates/application/src/query_metadata_data.rs` 由上游 v18.0.2 运行时内省生成；应用层新增 `QueryColumnView` 枚举与动态 `relationsToType` 查找，Web 层渲染 QueryColumn::Property/RelationOfType/RelationToType/RelationChild 结构；既有鉴权（需任意可见工作包）、未知 ID 404 与错误文案保持不变。

### 限制

- 自定义字段列、自定义字段过滤器（上游注册表以 `cf_(\d+)` 正则登记）及自定义字段排序/分组未实现（夹具无 custom_fields 数据）；插件/项目级额外元数据、非英文语言本地化与动态标题未覆盖。
- 元数据条目录制均为管理员 200 路径；各新条目的 403/401/非法 ID 组合沿用既有子集测试，未逐项复查；RelationToType 依赖 types 表动态解析（非夹具类型 ID 未录制）。
- 既有 columns[] 校验仍使用 14 列子集，未随元数据全量注册表自动扩展；`metadata` 静态表与 v18.0.2 默认注册表一致，但未覆盖运行期模块注册变化。

### 录制与验证

- 脚本 `tools/reference/record_query_metadata_full.py`；录制 `evidence/T04/reference/query_metadata_full_run1/2` 共 236 用例（200 236），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/query_metadata_full.rs`（2 个测试覆盖 236 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cd. 版本、标签与完成率分组（第八十二批）

### 已实现

- `groupBy` 新增 `targetVersions`（归一化参数 `target_versions`）、`observedInVersions`（`observed_in_versions`）、`labels` 与 `percentageDone`（`done_ratio`）；配合既有分组列，查询元数据注册表中的 12 个 groupable 列全部可用。
- 多值分组：target/observed versions 以 `STRING_AGG(version_id::text, '.' ORDER BY LOWER(name), id)` 作为分组键，labels 以 `STRING_AGG(label_id::text, '.' ORDER BY LOWER(name), id)` 作为分组键；`value` 为按名称排序后逗号连接的名称，`valueLink` 按分组键顺序输出带 `title` 的 `/versions/{id}` 或 `/labels/{id}` 链接数组；空值组 `value=null`、`valueLink=[]`。
- 完成率分组：`value` 为 `{done_ratio}%` 或 null，`valueLink=[{"href":null}]`，按 done_ratio 升序且 null 最后；groupBy 标题 `% Complete`。
- 分组排序与聚合：目标/观察版本与标签分组按名称小写串升序、空组最后；存储层新增对应分组聚合 SQL 与 `query_work_package_ids` 分组排序前缀；`showSums=true` 按组输出既有 WorkPackageSums；工作区与 member 路径复刻自链接参数与分组链接。
- 分组链接标题：Target versions / Observed in versions / Labels / % Complete，路径使用 `/api/v3/queries/group_bys/{targetVersions|observedInVersions|labels|percentageDone}`；`valueLink` 支持多元素数组与可选 `title` 字段。

### 限制

- 自定义字段 groupable 列、模块/插件运行期额外分组列与 `groupBy=version`（仅在 WorkPackageMultipleVersions 关闭时启用的单版本别名）未实现/未验证；不同 locale 的 LOWER 排序与标签/版本名称含非 ASCII 或多字节字符未覆盖。
- 多值组合去重/同名标签、超多版本组合与空结果组未单独验证；`showSums` 的组内成本仍沿用零值占位；此前 columns/highlightedAttributes/timestamps 与日期/关系过滤限制保持不变。

### 录制与验证

- 脚本 `tools/reference/record_work_package_groups_multi.py`；录制 `evidence/T04/reference/work_package_groups_multi_run1/2` 共 14 用例（200 14），两次逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_groups_multi.rs`（2 个测试覆盖 14 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ce. 工作包日期过滤器（第八十三批）

### 已实现

- 工作包集合 `filters` 新增日期与日期时间字段：`startDate`/`dueDate`（别名 `start_date`/`due_date`）支持操作符 `=d`、`>d`、`<d`、`<>d`、`!*`；`createdAt`/`updatedAt`（别名 `created_at`/`updated_at`）按上游 datetime_past 策略支持 `=d`、`>d`、`<d`、`<>d`。
- 校验与错误文案：操作符不在允许集合时返回 400 `Start date/Finish date/Created on/Updated on Operator is not set to one of the allowed values.`；值非 `YYYY-MM-DD` 时返回 400 `Start date/Finish date is not a valid date.` 或 `Created on/Updated on is not a valid datetime.`。
- 存储层过滤：日期列使用 `wp.start_date/due_date >= from::date`、`<= to::date` 与 `IS NULL`；日期时间列按 UTC 日界转换（`(date::timestamp AT TIME ZONE 'UTC')`）：`=d` 为 `[D 00:00 UTC, D+1 00:00 UTC]`（上界含次日 00:00），`>d` 为 `>= D 00:00 UTC`，`<d`/`<>d` 上界为 `<= to::date 00:00 UTC`（与上游 `DateTime.parse` + `datetime_range_clause` 的 `=d`/`<>d`/`<d` 语义一致）；组合过滤器与工作区路径复用既有集合查询/分页/链接逻辑。

### 限制

- 相对日期操作符（`t`、`w`、`t+`、`t-`、`>t-`、`<t-` 等）、datetime 字段 `!*`、非 ISO 日期格式、时区与本地化未实现/未验证；本批仅录制绝对日期子集。
- 日期时间范围按 UTC 日界实现，`<>d`/`<d` 上界为 to 当日 00:00（非当日结束），未单独验证恰好落在边界时刻的记录；跨字段日期组合仅录制 startDate+dueDate，与其余过滤/分组/列参数组合及自定义字段日期过滤未覆盖。

### 录制与验证

- 脚本 `tools/reference/record_work_package_date_filters.py`；录制 `evidence/T04/reference/work_package_date_filters_run1/2` 共 20 用例（200 18 + 400 2），两次 21 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_date_filters.rs`（2 个测试覆盖 20 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cf. 工作包集合列参数扩展与别名（第八十四批）

### 已实现

- `columns[]` 校验改为基于完整查询元数据注册表：49 个有效列可用（30 个属性列 + 11 个 relationsOfType 关系列 + relationChild + 7 个按 types 表校验存在性的动态 relationsToType{id} 列）；排除虽出现在元数据端点但不能作为查询列的 manualSorting/typeahead/exactMatch/semanticSimilarity。
- 列名规范化：支持 v3 驼峰名、下划线名与特殊别名（assigned_to/estimated_hours/remaining_hours/spent_hours/done_ratio/created_on/updated_on）以及连字符/字母数字切分（如 relationsToType-1 → relationsToType1）；输出始终使用规范 v3 列名。重复规范列按首次出现去重，空值跳过；非法列返回 400 `Invalid query column: {下划线列名}`（不存在的 relationsToType 类型同样拒绝）。
- 参数别名：列参数支持 `columns[]`、`c[]`、`column_names[]`（首个出现的别名键生效）；高亮参数同时支持 `highlightedAttributes[]`（保留重复项）与非括号 `highlightedAttributes`（重复时末值生效），值可为属性名、路径或下划线名（due_date→dueDate），可高亮列仍为 status/priority/dueDate；非法高亮错误文案保持既有行为。

### 限制

- 非括号单值 `columns`/`c`/`column_names` 在上游触发 500 内部错误，本批未复现该缺陷（Rust 忽略该参数）；多个非法列同时出现时上游返回 422 MultipleErrors 聚合（单个非法列 400 已对齐），本批未实现聚合错误；空数组 `highlightedAttributes[]=` 的上游 400 行为未实现/未验证。
- 非括号与括号高亮/列别名混用时的优先级、自定义字段列（cf_*）、运行期类型/插件列变化、大小写与非 ASCII 列名未实现/未验证；列参数仍只影响查询参数链接回写，不改变元素/内嵌 schema 内容。

### 录制与验证

- 脚本 `tools/reference/record_work_package_columns_full.py`；录制 `evidence/T04/reference/work_package_columns_full_run1/2` 共 30 用例（200 18 + 400 12），两次 31 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_columns_full.rs`（2 个测试覆盖 30 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cg. 工作包集合列表类过滤器（第八十五批）

### 已实现

- 集合过滤器新增负责人类 `responsible`（别名 `responsible_id`）与分类 `category`（别名 `category_id`），并为 `assignee`（别名 `assigned_to`/`assigned_to_id`）补齐操作符：`=`、`!`、`*`、`!*`；规范输出键统一为 `assignee`/`responsible`/`category`。
- 校验与错误文案：主体过滤器支持已登录用户值 `me`（SQL 替换为当前用户 ID）与 `-1` 特殊空值；非空操作符缺少有效值返回 400 `{Assignee|Accountable|Category} can't be blank.`，值不在允许集合返回 400 `{...} filter has invalid values.`，非法操作符返回 400 `{...} Operator is not set to one of the allowed values.`。
- 允许值范围：全局查询使用 `Principal.visible(viewer).not_builtin`（管理员可见全部非内置未删除主体；其他用户含可见项目成员、自身、同组用户及所属组）；工作区路径使用项目成员（排除锁定/删除与内置主体）；`category` 使用项目分类列表，无项目上下文的全局 category 过滤复现上游 500 internal（含别名与任意操作符）；无分类项目上 `*`/`!*` 可用而非空值返回 400。
- SQL 语义：`=` 为 `field IN (...)`（含 `-1` 时 `field IS NULL OR ...`）；`!` 为 `(field IS NULL OR field NOT IN (...))`（保留空值行，与上游 NotEquals 一致）；`*` 为 `IS NOT NULL`；`!*` 为 `IS NULL`；多过滤器仍按 AND 组合并回写查询链接。

### 限制

- 其它列表类过滤器（type/status/priority/author/targetVersion/parent/watcher 等）的操作符扩展、自定义字段过滤器、Group/PlaceholderUser 主体（夹具无对应记录）、`-1` 特殊值录制、全局角色 `view_all_principals` 非管理员路径与项目共享成员/锁定用户边界未实现/未验证；主体可见性 SQL 覆盖夹具角色（管理员/项目成员）但未对全部角色组合逐项录制。

### 录制与验证

- 脚本 `tools/reference/record_work_package_list_filters.py`；录制 `evidence/T04/reference/work_package_list_filters_run1/2` 共 44 用例（200 28 + 400 14 + 500 2），两次 45 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_list_filters.rs`（2 个测试覆盖 44 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ch. 工作包集合数值与布尔过滤器（第八十六批）

### 已实现

- 集合过滤器新增数值型 `percentageDone`（别名 `percentage_done`/`doneRatio`/`done_ratio`）、`estimatedTime`（别名 `estimated_time`/`estimatedHours`/`estimated_hours`）、`duration`，支持操作符 `=`、`!`、`>=`、`<=`、`*`、`!*`；规范输出键为 `percentageDone`/`estimatedTime`/`duration`。
- 数值校验与错误文案：操作符非法返回 400 `{label} Operator is not set to one of the allowed values.`；非整数返回 400 `{label} is not an integer.`；空白或空数组返回 `{label} can't be blank.`（空白值同时触发整数校验时为 `{label} can't be blank. and is not an integer.`）；label 分别为 `% complete`、`Work`、`Duration`；`=`/`!` 支持多值并校验全部值。
- 特殊语义：`estimatedTime !*` 匹配 `estimated_hours IS NULL OR estimated_hours = 0`；`duration !*` 匹配 `duration IS NULL OR duration = 0 OR 里程碑类型`，其余 duration 操作符均附加 `type.is_milestone = false`；`isMilestone`（别名 `is_milestone`）仅支持 `=`/`!` 与值 `t`/`f`，`=t` 或 `!f` 匹配里程碑类型、`=f` 或 `!t` 排除里程碑类型，非法操作符/非法值/空白/多值（`Is milestone only one value allowed`）均返回 400。
- 存储层新增 `push_numeric_condition`：`IN`、`NOT IN`（`!` 保留空值行）、`>=`、`<=`、`IS NULL`/`IS NOT NULL`（数值绑定为 `float8`），以及 estimated/duration/milestone 专用 SQL；支持多过滤器 AND 组合、工作区与成员路径。

### 限制

- 其它数值/布尔或列表字段过滤器（storyPoints、remainingTime、budget、自定义字段等）未实现；日期相对操作符、列表类其它过滤器操作符扩展、Ruby `Integer` 对下划线/十六进制等特殊字面量的解析差异与 i64 越界值未验证；`>=`/`<=` 多值仅按上游取首值（校验仍检查全部值）且未单独录制多值边界。

### 录制与验证

- 脚本 `tools/reference/record_work_package_numeric_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/work_package_numeric_filters_run1/2` 共 49 用例（200 34 + 400 15），两次 50 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_numeric_filters.rs`（2 个测试覆盖 49 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ci. 扩展列表类过滤器（第八十七批）

### 已实现

- `type`（别名 `type_id`）、`priority`（别名 `priority_id`）、`author`（别名 `author_id`）按上游 List 策略仅支持 `=`/`!`：校验允许值集合（全部类型、启用中的优先级、仅 User 类型且当前用户可见的主体并支持 `me`）、允许 `-1` 特殊值、拒绝空白/非法值/重复值，错误文案对应 `Type`/`Priority`/`Author`；`NOT IN` 语义为 `(field IS NULL OR field NOT IN (...))`。
- `author` 复用主数据可见性查询并新增 `user_only` 参数，只返回 User 主体（非管理员按可见项目成员/自身/同组/所属组计算，项目上下文取项目成员中的 User）；新增 `author` 与 `type` 的 `!` 与 NULL 包容 SQL、`priority` 的 NULL 包容与 `in_null` 支持。
- `status` 补齐操作符 `o`、`to_do`、`in_progress`、`c`、`*`、`=`、`!`：`o` 使用 `category IS DISTINCT FROM 'closed'`，其余类别分别按 `to_do`/`in_progress`/`closed` 过滤，`*` 为 `status_id IS NOT NULL`；`=`/`!` 校验全部状态 ID 与 `-1`/重复/空白；无值操作符校验非空附加 values；`!` 保留空值行；`status_id` 别名归一化为 `status`。
- 补充 `parse_list_filter_condition` 重复值拒绝，并统一 `status`/`type`/`priority`/`author` 的查询参数回写（保留操作符与 values，含无值操作符附加 values）。

### 限制

- `type` 允许值使用全部类型列表，未按项目 `rolled_up_types` 对项目类型层级/共享类型做差异化校验（夹具工作区路径未触发差异）；`parent`（HugeList/语义标识符/可见工作包范围）、`watcher`、`version`/`targetVersion` 其余操作符、关系过滤器与自定义字段过滤器未实现/未验证；无值状态操作符携带非法附加值的错误路径未单独录制。

### 录制与验证

- 脚本 `tools/reference/record_work_package_list_filters_ext.py`（4 线程并发录制）；录制 `evidence/T04/reference/work_package_list_filters_ext_run1/2` 共 60 用例（200 32 + 400 28），两次 61 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_list_filters_ext.rs`（2 个测试覆盖 60 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cj. 工作包集合父级过滤器（第八十八批）

### 已实现

- `parent`（别名 `parent_id`）按上游 HugeList 策略支持 `=` 与 `!`：候选值校验为当前用户可见工作包 ID（全局取全部可见工作包，工作区取项目及其后代子树内的可见工作包），并接受占位值 `{id}` 与 `templated`；重复值按唯一集合校验并允许、保留原值回写。
- 错误聚合遵循上游校验顺序：先操作符（`Parent Operator is not set to one of the allowed values.`），再空白（`can't be blank.`），最后值集合（`filter has invalid values.`），多错误以 ` and ` 连接（例如 `Parent Operator is not set to one of the allowed values. and filter has invalid values.`、`Parent can't be blank. and filter has invalid values.`）；不再接受数字解析专属旧文案。
- 查询语义：`=` 为 `parent_id IN (...)`，仅含占位值时无有效 ID 返回 0 条（复现上游 `0=1`）；占位值与数字混合时仅按数字 ID 过滤；`!` 为 `(parent_id IS NULL OR parent_id NOT IN (...))`（包含无父级工作包）；支持多值、工作区路径与成员可见范围。

### 限制

- 语义标识符值（如 `demo-project-2`）在夹具中被上游判为非法（未启用语义 ID 或需实际标识符格式），本批未实现语义 ID 解析与 `ids_by_display_id` 转换；层级后代项目/共享工作包可见范围未单独验证；`watcher`、`version`/`targetVersion` 其余操作符、关系/自定义字段过滤器与 `timestamps`/`select` 仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_work_package_parent_filter.py`（4 线程并发录制）；录制 `evidence/T04/reference/work_package_parent_filter_run1/2` 共 27 用例（200 16 + 400 11），两次 28 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_parent_filter.rs`（2 个测试覆盖 27 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ck. 工作包集合版本类过滤器（第八十九批）

### 已实现

- 新增 `observedInVersion`（别名 `observed_in_version`）过滤器，并扩展 `targetVersion`（别名 `target_version`/`target_version_id`/`version`/`version_id`）支持完整操作符：`=`、`!`、`*`、`!*`、`o`、`c`、`l`；规范输出键为 `targetVersion`/`observedInVersion`。
- 候选版本校验：全局查询使用 `Version.visible`（管理员全部活跃项目版本；非管理员按项目权限与共享范围，夹具无可见版本时判非法），工作区路径使用项目共享版本；支持 `-1` 字面版本 ID（结果为空但合法），拒绝空白/非法值/重复值并返回 `Target versions`/`Observed in versions` 对应文案。
- 查询语义：`=`/`!` 通过 `work_package_versions` 关联表按 `kind='target'|'observed_in'` 的 `EXISTS`/`NOT EXISTS` 过滤（`!` 为非匹配版本的全部工作包）；`*`/`!*` 按是否存在任意目标/观察版本过滤；`o`/`c`/`l` 关联 `versions.status`（open/closed/locked）过滤；无值操作符对非空附加 values 做候选校验。

### 限制

- `version` 在 v18.0.2 多版本设置下映射到 `targetVersion`（旧单版本分支不可用），其他版本共享/层级边界未单独验证；`watcher`、关系/自定义字段过滤器、`timestamps`/`select` 仍未实现；版本状态 closed/locked 夹具无样本，仅验证空结果路径。

### 录制与验证

- 脚本 `tools/reference/record_work_package_version_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/work_package_version_filters_run1/2` 共 40 用例（200 28 + 400 12），两次 41 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_version_filters.rs`（2 个测试覆盖 40 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cl. 工作包集合观察者过滤器（第九十批）

### 已实现

- 新增 `watcher`（别名 `watcher_id`）过滤器，仅支持 `=` 与 `!`，规范输出键 `watcher`；非法操作符返回 `Watcher Operator is not set to one of the allowed values.`。
- 候选取值：始终接受已登录用户的 `me`；拥有 `view_work_package_watchers` 权限（管理员、或项目/任意活跃项目角色含该权限）时额外接受可见 User 主体（复用 `filter_principal_ids(user_only=true)`），无权限成员仅接受 `me`；校验空白/非法值/重复值并返回 `Watcher can't be blank.`/`Watcher filter has invalid values.`。
- 存储层新增 `can_view_work_package_watchers(viewer, project_id)`（管理员直接允许；项目上下文复用 `project_permissions`；全局按活跃项目成员角色/公开项目内置角色检查权限），并新增 `watcher_ids`/`watcher_not_ids` 字段及基于 `watchers` 表 WorkPackage 观察记录的 `IN`/`NOT IN` SQL（包含 `!` 对未观察工作包的语义、`-1` 特殊值及多值支持）。

### 限制

- 夹具 `watchers` 表 8 条均属 News/Meeting、无 WorkPackage 观察记录，故本批响应仅验证 0 条与全部工作包路径；非管理员拥有 `view_work_package_watchers` 权限时对其他用户观察值叠加项目白名单过滤与自观察 OR 组合的上游细节未单独验证；关系/自定义字段过滤器与 `timestamps`/`select` 仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_work_package_watcher_filter.py`（4 线程并发录制）；录制 `evidence/T04/reference/work_package_watcher_filter_run1/2` 共 24 用例（200 13 + 400 11），两次 25 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_watcher_filter.rs`（2 个测试覆盖 24 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cm. 工作包集合关系过滤器（第九十一批）

### 已实现

- 新增 11 个关系过滤器：`relates`（别名 `relates_id`）、`precedes`、`follows`、`duplicates`、`duplicated`、`blocks`、`blocked`、`partof`、`includes`、`requires`、`required`（均支持 `_id` 别名，规范输出键为裸名）。
- 沿用 HugeList 校验：仅支持 `=`/`!`，候选值为当前用户可见工作包（全局全部可见、工作区项目子树可见），接受 `{id}`/`templated` 占位与重复值；按“操作符 → 空白 → 值集合”聚合错误，标签分别为 Related to/Precedes/Follows/Duplicates/Duplicated by/Blocks/Blocked by/Part of/Includes/Requires/Required；纯占位值 `=` 返回 0 条，`!` 无有效 ID 时不过滤。
- 关系方向与规范化：`relates` 为无向（from→to 或 to→from 双向 OR；`!` 为两个 NOT IN 的 AND）；其余按上游 canonical 关系类型与方向映射（如 precedes/follows → `follows`、blocks/blocked → `blocks`、duplicates/duplicated → `duplicates`、includes/partof → `includes`、requires/required → `requires`），在 `relations` 表上构造 `IN`/`NOT IN` 子查询；支持多关系过滤器 AND 组合与工作区范围。

### 限制

- 夹具 `relations` 表仅有 8 条 `follows` 记录，因此 positives 仅覆盖 precedes/follows 非空结果；其余关系类型仅验证 0 条与全部路径（!）；`relates` 无向混合样本、关系目标可见性、多关系组合、语义标识符值及关系延迟 lag 未单独验证；自定义字段过滤器与 `timestamps`/`select` 仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_work_package_relation_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/work_package_relation_filters_run1/2` 共 56 用例（200 21 + 400 35），两次 57 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_relation_filters.rs`（2 个测试覆盖 56 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cn. 用户列表过滤器扩展（第九十二批）

### 已实现

- `GET /api/v3/users` 新增过滤器：`name`（`=`/`!`/`~`/`!~`，按 `settings.user_format` 拼接格式化姓名并做小写/unaccent 匹配）、`anyNameAttribute`（别名 `any_name_attribute`，`~`/`**`/`!~`，匹配姓名/登录/邮箱拼接字段，管理员含邮箱），错误文案按 `Filters Name ...`/`Filters Name attributes ...`。
- `member`（输出规范键 `membership`）支持 `=`/`!`/`*`/`!*`，校验整数项目 ID（空白合并 `can't be blank. and is not an integer.`、非法为 `is not an integer.`、未知项目 ID 合法但返回 0），SQL 仅统计项目级成员关系（`entity_type IS NULL AND entity_id IS NULL`）。
- `group` 支持 `=`/`!`/`*`/`!*`，按用户组表与 `group_users` 校验/查询；`blocked` 仅支持 `=`/`!` 与值 `blocked`，按 `brute_force_block_after_failed_logins`/`brute_force_block_minutes` 设置构造失败登录阻塞条件。
- 未知用户过滤器错误使用短语化 humanize（`member_of_project` → `Member of project`）；`list_users_page` 传递 `user_format` 并新增 `int_in_clause_i64`。

### 限制

- 用户列表仍仅管理员可访问（非管理员 403 既有行为）；`sortBy` 尚未支持 `name`/`group` 排序；`consented_at`、自定义字段过滤器、非管理员 `view_user_email` 差异、用户组非空夹具（当前 `group_users` 为空）与 `name` 多值 `~`/`!~` 边界未验证；`blocked` 依赖当前时间但夹具无阻塞用户。

### 录制与验证

- 脚本 `tools/reference/record_users_list_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/users_list_filters_run1/2` 共 43 用例（200 29 + 400 14），两次 44 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/users_list_filters.rs`（2 个测试覆盖 43 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2co. 用户列表姓名排序与同意时间过滤器（第九十三批）

### 已实现

- `GET /api/v3/users` 的 `sortBy` 新增 `name`（升/降序），按 `settings.user_format` 使用与上游一致的拼接表达式（`concat_ws(' ', firstname, lastname)`、`lastname firstname`、`login` 等）并小写排序，支持与 `id`/`login` 多键排序组合与非法方向 400（`Orders Name is not set to one of the allowed values.`）。
- 新增 `consentedAt`（别名 `consented_at`）过滤器，实现上游 datetime_past 的绝对日期子集：`=d`、`>d`、`<d`、`<>d`（支持单端空值），按 UTC 日界转换为 `u.consented_at` 比较条件；错误文案为 `Filters Consented at ...`（非法操作符、空白、`is not a valid date time.`）。
- 夹具用户 `consented_at` 全为空，200 路径均返回 0 条；`<>d` 单端开放与 UTC 边界 SQL 复现上游语义。

### 限制

- `consentedAt` 相对日期操作符（`>t-`、`<t-`、`t-`、`t`、`w`）与非 ISO 日期格式未实现；群组排序（上游夹具下返回空集合的异常行为）未实现；`name` 排序同值时仅以 `id DESC` 兜底，未验证与上游无二级排序的物理顺序差异；`select` 投影与自定义字段过滤器仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_users_list_sort_consent.py`（4 线程并发录制）；录制 `evidence/T04/reference/users_list_sort_consent_run1/2` 共 17 用例（200 12 + 400 5），两次 18 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/users_list_sort_consent.rs`（2 个测试覆盖 17 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cp. 项目列表过滤器扩展（第九十四批）

### 已实现

- `GET /api/v3/projects` 新增过滤器：`public`（Public）、`templated`（Template project）、`favorited`/`favored`（Favorite）布尔单值过滤，仅支持 `=`/`!` 与 `t`/`f`；按上游错误顺序聚合 `can't be blank.`、`filter has invalid values.`、`only one value allowed`，并保留 `favored` 原键回写。
- 新增 `name`（`=`/`!`/`~`/`!~`，小写全等/包含/不包含）、`id`（`=`/`!` 整数校验、重复允许、未知 ID 合法但 0 条）与 `projectStatusCode`（别名 `project_status_code`/`project_status`，状态码 0–5 的 `=`/`!`/`*`/`!*`、`-1` 特殊空值、NULL 包容与错误文案）。
- 存储层按当前用户在 `favorites` 表执行 `EXISTS`/`NOT EXISTS` 收藏过滤，布尔列按 `IS NULL OR false` 语义处理；状态码/名称/ID 过滤生成对应 SQL，并支持多过滤器 AND 与既有两个过滤器组合。

### 限制

- 项目列表其余过滤器（`memberOf`/`ancestor`/`parent`/`projectPhase`/`customField`/`visible`/`typeahead` 等）与排序项 `projectStatus` 未实现；夹具收藏表为空、无公开/模板项目，正向路径仅验证 0 条；`public`/`templated`/`favorited` 非管理员/匿名与公开项目路径未验证。

### 录制与验证

- 脚本 `tools/reference/record_projects_list_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/projects_list_filters_run1/2` 共 60 用例（200 34 + 400 26），两次 61 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/projects_list_filters.rs`（2 个测试覆盖 60 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cq. 工作包集合文本与附件过滤器（第九十五批）

### 已实现

- 新增 `subjectOr`（别名 `subject_or_id`/`subjectOrId`）：仅支持 `**`，按首值分词对 `subject` 做全词 ILIKE（AND），当所有 values 可解析为整数时追加 `id IN (...)`，两者 OR；空白/无效值返回 `Subject or id can't be blank. and is invalid.`。
- 新增 `comment`：仅支持 `~`/`!~`，通过 `journals` 表中 WorkPackage 备注（`restricted = false`）分词 ILIKE 的 `EXISTS`/`NOT EXISTS` 过滤；标签/空白/非法操作符错误与上游一致。
- 新增 `search`：仅支持 `**`，分词后对 subject、description、公开 comment（以及夹具无样本的附件未纳入）做 OR 包含匹配；空白返回 `Search can't be blank. and is invalid.`。
- 新增 `attachmentFileName`（别名 `attachment_file_name`）与 `attachmentContent`（别名 `attachment_content`）：仅支持 `~`/`!~`，通过 `attachments` 容器表 `EXISTS`/`NOT EXISTS` 对 filename/fulltext 做分词 ILIKE；夹具无 WorkPackage 附件，200 路径仅验证 0 条与全部路径。
- 新增 `token_like_clauses` 辅助与 `SubjectOrCondition`/`TextFilterCondition` 字段，支持组合过滤器与工作区/成员路径。

### 限制

- `search` 未纳入附件内容/文件名 TSV 检索与自定义字段配置（夹具无 WorkPackage 附件与自定义字段）；`comment`/`search` 内部备注可见条件仅使用 `restricted = false`，未复刻项目 `view_internal_comments` 权限分支；附件过滤未使用 PostgreSQL TSVECTOR 分词（用 ILIKE 近似）；`subjectOr` 多值语义与语义标识符未验证；相对日期与自定义字段过滤器仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_work_package_text_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/work_package_text_filters_run1/2` 共 29 用例（200 18 + 400 11），两次 30 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_text_filters.rs`（2 个测试覆盖 29 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cr. 工作包集合祖先/成员组/角色过滤器（第九十六批）

### 已实现

- 新增 `ancestor`（别名 `ancestor_id`）：沿用 HugeList 校验（`=`/`!`、可见工作包候选、`{id}`/`templated`、重复允许、错误聚合，标签 `Descendants of`）；SQL 通过 `work_package_hierarchies` 取选定祖先的后代并排除所选祖先本身，`!` 使用 `NOT IN` 子查询；纯占位 `=` 返回 0 条。
- 新增 `memberOfGroup`（别名 `member_of_group`，标签 `Assignee's group`）：按可见用户组校验，支持 `=`/`!`/`*`/`!*`；将组映射为 `group_users` 成员用户集合后，按 `assigned_to_id` 的 IN/NOT IN（NULL 包容、空集合 1=0/1=1）过滤。
- 新增 `assignedToRole`（别名 `assigned_to_role`，标签 `Assignee's role`）：候选角色为具有 `work_package_assigned` 权限的角色，支持 `=`/`!`/`*`/`!*` 与重复/空白/非法值错误；通过 `member_roles`/`members` 映射用户（`=`/`!` 按项目上下文限制成员项目，`*`/`!*` 取全局角色成员）后按 `assigned_to_id` 过滤。
- 新增仓储方法 `group_member_user_ids`、`assigned_role_ids`、`role_member_user_ids`，以及 `parse_list_optional_filter` 统一列表类错误聚合与解析。

### 限制

- 夹具用户组为空，`memberOfGroup` 正向仅验证 0 条与全部路径；`assignedToRole` 非管理员/项目角色范围仅覆盖夹具角色（Member/Reader/Project admin）；成员过滤未区分实体成员（WorkPackage share 角色），`ancestor` 语义标识符值与跨项目层级未验证；自定义字段过滤器与 `timestamps`/`select` 未实现。

### 录制与验证

- 脚本 `tools/reference/record_work_package_ancestor_group_role.py`（4 线程并发录制）；录制 `evidence/T04/reference/work_package_ancestor_group_role_run1/2` 共 44 用例（200 26 + 400 18），两次 45 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_ancestor_group_role.rs`（2 个测试覆盖 44 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cs. 工作包集合标签与日期区间过滤器（第九十七批）

### 已实现

- 新增 `label`（别名 `label_id`，标签 `Labels`）：按全部标签列表校验，支持 `=`/`!`/`*`/`!*` 与重复/空白/非法值错误；`=`/`!` 通过 `labelings` 的 `labelable_type='WorkPackage'` 子查询过滤（`-1` 作为无匹配标签 ID），`*`/`!*` 按是否存在任意标签过滤。
- 新增 `datesInterval`（别名 `dates_interval`，标签 `Date range`）：仅支持 `<>d`，校验空白、非 ISO 日期与操作符；下界存在时按上游三段 OR 语义过滤：跨越下界（`start_date <= from AND due_date > from`）、开始日期区间、结束日期区间；支持单端（上界为空）与单日区间。
- 复现上游下界为空的 500 内部错误（空字符串加 to 值），保持上界为空 200 与两端空白 400 的边界行为；支持工作区路径与组合过滤。

### 限制

- 标签夹具 5 个标签与 WorkPackage 关联已覆盖，但非管理员可见标签范围、标签组与删除态未验证；`datesInterval` 仅绝对日期 `<>d` 子集（无相对操作符），非法下界空值的 500 为上游缺陷复现；自定义字段过滤器、成员共享过滤器与 `timestamps`/`select` 仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_work_package_label_dates.py`（4 线程并发录制）；录制 `evidence/T04/reference/work_package_label_dates_run1/2` 共 29 用例（200 16 + 400 12 + 500 1），两次 30 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_label_dates.rs`（2 个测试覆盖 29 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ct. 工作包集合共享与指派组过滤器（第九十八批）

### 已实现

- 新增 `sharedWithMe`（别名 `shared_with_me`）：布尔单值过滤（`=`/`!` + `t`/`f`，错误聚合含重复/多值），按当前用户的工作包共享成员记录（`members.entity_type='WorkPackage'`）IN/NOT IN 过滤；支持 share/member 角色差异。
- 新增 `assigneeOrGroup`（别名 `assignee_or_group`，标签 `Assignee or belonging group`）：按可见主体 + `me` 校验，支持 `=`/`!`；将取值的组成员（`group_member_user_ids`）与用户所属组（`user_group_ids`）扩张后按 `assigned_to_id` 的 IN/NOT IN（NULL 包容、空集合）过滤；`*`/`!*` 复现上游 500 内部错误。
- 新增 `sharedWithUser`（别名 `shared_with_user`，标签 `Shared with users`）：支持 `=`（任一共享）、`&=`（全部共享）与 `*`（存在共享），按可分享主体（active/invited 的 User/Group，排除锁定/删除/builtin 与不可见主体）校验唯一值并允许重复；按 `view_shared_work_packages` 角色权限计算可见项目范围（仅共享给当前用户本人时不限制项目），非本人查询附加项目范围条件与每用户 `EXISTS` 检查。
- 新增仓储方法 `user_group_ids`、`shareable_principal_ids`、`projects_allowed_to_permission`。

### 限制

- 夹具仅一条 WorkPackage 共享（用户 6→WP38）与一个共享角色账号，`sharedWithUser` 的 `&=` 多用户全命中/分组主体/非管理员权限边界仅部分验证；`sharedWithMe` 共享角色响应元素裁剪未逐项核对；`assigneeOrGroup` 的 `*`/`!*` 为上游 500 缺陷复现，组扩张依赖夹具空 `group_users`；自定义字段过滤器与 `timestamps`/`select` 未实现。

### 录制与验证

- 脚本 `tools/reference/record_work_package_shared_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/work_package_shared_filters_run1/2` 共 46 用例（200 27 + 400 17 + 500 2），两次 47 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_shared_filters.rs`（2 个测试覆盖 46 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cu. 角色过滤与项目排序（第九十九批）

### 已实现

- 角色过滤器新增 `allowsBecomingAssignee`（别名 `allows_becoming_assignee`）：支持 `=`/`!` 与 `t`/`f` 布尔单值（`=t`/`!f` 为 true，`=f`/`!t` 为 false），错误聚合含空白、非法值、非法操作符与多值/重复，响应过滤器键回写 `allowsBecomingAssignee`；数据库按角色权限 EXISTS（`work_package_assigned`）与 NOT EXISTS（其他权限存在）过滤。
- 项目列表 `sortBy` 新增 `projectStatus`（映射 `p.status_code`）及 v3 名 `status_code` 映射；按 PostgreSQL 排序语义与上游录制逐字节一致。

### 限制

- 角色过滤器仅 `allowsBecomingAssignee` 布尔语义，其他角色过滤器（grantNewRoles 等）与错误文案细节未覆盖；项目排序仅 `projectStatus` 与 `name` 组合，其余项目过滤器（memberOf/ancestor/parent/projectPhase/customField/visible/typeahead）与 `select`/导出仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_roles_filter_project_sort.py`（4 线程并发录制）；录制 `evidence/T04/reference/roles_filter_project_sort_run1/2` 共 17 用例（200 11 + 400 6），两次 18 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/roles_filter_project_sort.rs`（2 个测试覆盖 17 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cv. 项目列表扩展过滤器（第一百批）

### 已实现

- 新增 `memberOf`（别名 `member_of`/`member_of_id`，标签 `I am member`）：仅支持 `=` + `t`/`f` 单值，错误聚合与布尔过滤一致（`!`/`*` 非法操作符、空白、非法值、重复与多值）；按当前用户的项目成员关系（排除实体成员，成员所在项目需 active）过滤 `with_member`/`without_member`。
- 新增 `principal`（标签 `User or group`）：`ListOptional` 操作符 `=`/`!`/`*`/`!*`，按 `Principal` 可见 ID 集合校验（排除 status=5 删除用户，支持 `-1` 与重复拒绝），通过 `members` 表项目级成员关系（排除 `entity_type/entity_id` 非空的共享成员）生成 `EXISTS/NOT EXISTS` 条件。
- 新增 `typeahead`（标签 `Search`）：仅 `**` 操作符；单关键词回退 `name_and_identifier` 的 OR 匹配，多词按空白分词后逐词 `identifier/name` AND 匹配，大小写不敏感。
- 新增 `visible`（标签 `Visible`）：仅 `=` 单用户，按 `User` 可见 ID 集合校验（排除删除用户、支持 `-1`），按目标用户的 `Project.visible` 语义（活跃管理员全部、匿名公开可见、普通用户活跃公开或成员项目）与当前视图范围求交。
- 新增仓储方法 `project_filter_actor_ids`（一次查询返回 `principal_ids` 与 `visible_user_ids`）。

### 限制

- `memberOf` 的成员关系依赖夹具项目成员样本（管理员属于项目 1/2、成员样本属于项目 3）；`principal` 仅覆盖项目级成员（夹具唯一共享成员实体被排除语义已验证）；`visible` 仅覆盖夹具 4 个项目及现有用户状态，无公开项目/归档项目与 Group/PlaceholderUser 样本；`typeahead` 仅覆盖夹具 4 项目文本。
- 项目列表其余过滤器（createdAt/updatedAt/parent/ancestor/project_phase/type/customField 等）与排序扩展、`select`/导出仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_projects_filters_ext.py`（4 线程并发录制）；录制 `evidence/T04/reference/projects_filters_ext_run1/2` 共 66 用例（200 35 + 400 31），两次 67 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/projects_filters_ext.rs`（2 个测试覆盖 66 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cw. 项目列表日期、父级、祖先过滤器与排序扩展（第一百零一批）

### 已实现

- 新增 `createdAt`/`updatedAt`（别名 `created_at`/`updated_at`，标签 `Created on`/`Updated on`）：实现 `datetime_past` 的 `=d`、`>d`、`<d`、`<>d` 绝对日期操作符与 UTC 日界（`=d` 下界当日 00:00、上界次日 00:00；`>d` 下界当日 00:00；`<d`/`<>d` 上界当日 00:00；`<>d` 支持单端/双端与忽略第三个值，并校验全部输入值），错误覆盖操作符、空白与非法日期文案。
- 新增 `parent`（别名 `parent_id`，标签 `Subproject of`）：`ListOptional` 操作符 `=`/`!`/`*`/`!*`，按当前用户可见项目 ID 集合校验，支持 `-1` 映射 NULL、NOT IN 的 NULL 包容、重复/空白/非法值与操作符错误。
- 新增 `ancestor`（别名 `ancestor_id`，标签 `Ancestor`）：仅支持 `=`/`!`，IntegerList 校验（空白、整数解析、重复允许），按嵌套集合 `lft/rgt` 生成 EXISTS/NOT EXISTS 条件。
- 仓储方法 `project_filter_actor_ids(viewer)` 扩展返回 `visible_project_ids`；项目排序新增 `typeahead`（列映射为 `lft ASC` 且忽略方向参数，方向校验与回写保留，错误文案按上游 `Autocomplete` 标签），并纳入 `identifier`/`createdAt`/`updatedAt`/`public`/`lft`/`id`/`name`/`projectStatus` 及蛇形别名的对照录制。

### 限制

- 日期过滤器仅实现绝对日期操作符，未实现相对时间操作符（`t`/`w`/`t-`/`>t-`/`<t-`）与 datetime 字符串输入；夹具无嵌套项目（`parent_id` 均为 NULL），`parent` 非空匹配与 `ancestor` 非空后代匹配仅覆盖 0 结果/NOT EXISTS 路径；项目 `latestActivityAt` 排序、其余项目过滤器（project_phase/type/customField 等）与 `select`/导出仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_projects_filters_date_parent_sort.py`（4 线程并发录制）；录制 `evidence/T04/reference/projects_filters_date_parent_sort_run1/2` 共 90 用例（200 57 + 400 33），两次 91 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/projects_filters_date_parent_sort.rs`（2 个测试覆盖 90 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cx. 项目最新活动过滤器与排序（第一百零二批）

### 已实现

- 新增 `latestActivityAt`（别名 `latest_activity_at`，标签 `Latest activity at`）：复用 `datetime_past` 的 `=d`/`>d`/`<d`/`<>d` 绝对日期操作符与 UTC 日界，错误覆盖操作符/空白/非法日期；过滤值按 6 路项目活动提供者（WorkPackage、Project、Changeset/Repository、News、WikiPage/Wiki、Message/Forum）UNION ALL 后按项目取 `MAX(updated_at)` 计算，与上游 `Project.latest_activity_sql` 一致。
- 项目排序新增 `latestActivityAt`（别名 `latest_activity_at`）：按同一最新活动表达式升降序排序（ASC/DESC 与 PostgreSQL NULLS 语义一致，未显式指定 id 时追加 `p.id DESC` 稳定排序），归一化响应键 `latestActivityAt`。
- 项目排序错误文案改为短语化键名：非法键（如 `latestActivity` → “Latest activity does not exist.”）与非法方向（`latestActivityAt` → “Latest activity at …”），保留 `typeahead` → `Autocomplete` 特例。

### 限制

- 仅覆盖夹具中非空的 WorkPackage/Project/News/WikiPage 活动提供者，Changeset/Repository 与 Message/Forum 夹具为空仅以 SQL 结构对齐；活动提供者注册变化、时区设置变化、相对日期操作符与 datetime 字符串输入未验证/未实现。
- `latestActivityAt` 的 `available?` 仅管理员在 schema 中可见，但 API 过滤/排序对普通成员同样生效已录制；项目剩余过滤器（project_phase/type/customField 等）与 `select`/导出仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_projects_latest_activity.py`（4 线程并发录制）；录制 `evidence/T04/reference/projects_latest_activity_run1/2` 共 33 用例（200 24 + 400 9），两次 34 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/projects_latest_activity.rs`（2 个测试覆盖 33 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cy. 项目列表阶段过滤器（第一百零三批）

### 已实现

- 新增 `projectPhaseAny`（别名 `project_phase_any`，标签 `Project phase: any`）与动态阶段过滤器 `projectPhase{id}`（别名 `project_phase_{id}` 及 `projectPhase{id}` 形式，标签 `Project phase: {阶段名小写}`）：按 `project_phase_definitions` 校验定义存在性，未知或 0 定义返回 `Filters Project phase {id} filter does not exist.`。
- 日期操作符实现 `=d`（阶段覆盖该日：`start_date <= date AND finish_date >= date`）、`<>d`（`start_date >= start` 且 `finish_date <= end`，支持首/尾空白单端与单值双端）、`!*`（`start_date` 与 `finish_date` 均为空）；兼容实现 `t`/`w` 相对窗口但未录制（依赖当前日期）。
- 错误文案覆盖操作符不在白名单（`is not set to one of the allowed values.`）、空白（`can't be blank.`）与非法日期（`is not a valid date.`），阶段名标签按上游小写化。
- 阶段权限过滤按 `Project.allowed_to(current_user, :view_project_phases)` 语义（复用 `project_permission_visibility_clause`）并限定 `project_phases.active = true`；阶段定义 ID 与名称随 `project_filter_actor_ids` 一并加载。

### 限制

- 相对日期操作符（`t`/`w`）与 `>d`/`<d` 等 Date 策略额外操作符未录制；夹具仅项目 1 有 4 个活跃阶段、无嵌套/归档项目，`!*` 与无阶段项目返回空路径已覆盖；非管理员且有 `view_project_phases` 权限的非空场景、阶段定义动态增删、自定义字段过滤器与 `select`/导出仍未验证/实现。

### 录制与验证

- 脚本 `tools/reference/record_projects_project_phase_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/projects_project_phase_filters_run1/2` 共 39 用例（200 26 + 400 13），两次 40 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/projects_project_phase_filters.rs`（2 个测试覆盖 39 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2cz. 项目列表类型与类型变体过滤器（第一百零四批）

### 已实现

- 新增 `type`（别名 `type_id`/`typeId`，标签 `Type`）：仅支持 `=`/`!`，按 `types` 表 ID 集合校验（非法值、重复与空白错误，支持 `-1` 映射 NULL 语义），按 `project_types` 表 `type_id` 生成 `EXISTS`/`NOT EXISTS` 条件。
- 新增 `typeVariant`（别名 `type_variant`/`type_variant_id`/`typeVariantId`，标签 `Work package type variant`）：同类 List 校验与 `=`/`!` 操作符，按 `type_variants` 表 ID 集合校验并以 `variant_id` 生成 `EXISTS`/`NOT EXISTS` 条件。
- 两者支持与 `public`/`name`/`type`/`typeVariant` 等组合过滤；响应过滤器规范化键回写为 `type` 与 `typeVariant`。
- `project_filter_actor_ids` 扩展加载 `type_ids` 与 `type_variant_ids`。

### 限制

- 夹具项目 1/2 各具 3/6 个类型行且全部指向默认变体，`=`/`!` 与 `-1` 路径已验证；非默认变体名称、项目专属变体、类型位置顺序与自定义类型动态变化未验证；项目其余过滤器（customField/projectSpecificValues/userAction/availableAttributes 等）、`select`/导出仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_projects_type_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/projects_type_filters_run1/2` 共 40 用例（200 25 + 400 15），两次 41 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/projects_type_filters.rs`（2 个测试覆盖 40 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2da. 项目阶段排序与 portfolio/program 过滤器（第一百零五批）

### 已实现

- 项目排序新增动态阶段排序 `projectPhase{id}`（别名 `project_phase_{id}` 与 `projectPhase{id}` 数字形式，列标记 `project_phase` 并携带定义 ID）：按阶段定义存在性校验（未知 ID 返回上游原文 `Orders Project phase {id} Translation missing: en.activerecord.errors.messages.does_not_exist`）、方向校验文案 `Orders Project phase {id} is not set to one of the allowed values.`、规范化键回写 `projectPhase{id}`；排序按 `ProjectPhaseOrder` 语义先 `start_date` 后 `finish_date`（升/降序与 PostgreSQL 默认 NULL 顺序一致），并通过 `view_project_phases` 权限过滤阶段可见性。
- `ListOrder` 新增可选参数 `parameter: Option<i64>` 承载阶段定义 ID，不影响其他列表排序。
- 新增 `portfolio`（标签 `Part of portfolio`）与 `program`（标签 `Part of program`）过滤器：`ListOptional` 操作符 `=`/`!`/`*`/`!*`，IntegerListOptional 校验（仅整数、省略重复与多值允许、空白/非整数错误聚合），按嵌套集合 `lft/rgt` 与祖先 `workspace_type` 生成 `EXISTS`/`NOT EXISTS` 条件。
- 项目列表排序改为项目专用 `project_order_by_sql`，可在排序表达式中追加权限与阶段参数绑定。

### 限制

- 夹具无 portfolio/program 类型祖先（全部为 project 工作区），`=`/`!` 非空命中与 `*` 命中路径仅覆盖空结果，`!*` 与成员可见范围已覆盖；非管理员带 `view_project_phases` 权限的非空阶段排序、`requiredDiskSpace`/customField 排序、项目剩余 customField/availableAttributes/projectSpecificValues/userAction 过滤器与 `select`/导出仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_projects_phase_sort_portfolio_program.py`（4 线程并发录制）；录制 `evidence/T04/reference/projects_phase_sort_portfolio_program_run1/2` 共 37 用例（200 28 + 400 9），两次 38 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/projects_phase_sort_portfolio_program.rs`（2 个测试覆盖 37 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2db. 项目自定义字段过滤器与磁盘空间排序（第一百零六批）

### 已实现

- 新增 `availableProjectAttributes`（别名 `available_project_attributes`，标签 `Available project attributes`）：`=`/`!` 与 List 校验（`project_custom_field_project_mappings` 去重 `custom_field_id` 集合 + `-1`），`=` 走 `p.id IN (SELECT project_id ...)`，`!` 走 `NOT IN`。
- 新增 `availableCustomFieldsProjects`（别名 `available_custom_fields_projects`，标签 `Available custom fields projects`）：`=`/`!` 与 `WorkPackageCustomField` ID 集合校验，按 `project_types → type_variants → form_configuration_attributes` 生成 EXISTS/NOT EXISTS，包含 `custom_field_{id}` 排除元素条件（`COALESCE(..., ARRAY[]::text[])`）。
- 新增 `projectSpecificValues`（别名 `project_specific_values`，标签 `Project-specific values`）：仅 `=` 操作符与 `project_specific_value_restriction` 非空自定义字段 ID 集合校验；非管理员追加 `filter does not exist.` 校验错误并与基础错误按上游顺序拼接；SQL 为 `p.id IN (SELECT project_id FROM custom_field_project_specific_value_restrictions WHERE custom_field_id IN (...))`。
- 未注册动态自定义字段键 `customField1`/`cf_N` 返回上游原文 `Filters Cf {id} filter does not exist.`。
- 项目排序新增 `requiredDiskSpace`（别名 `required_disk_space`）：按 WikiPage/WorkPackage 附件文件大小之和与仓库 `required_storage_bytes` 计算表达式排序，方向校验文案 `Orders Required disk space is not set to one of the allowed values.`。
- `project_filter_actor_ids` 扩展加载 `viewer_is_admin`、`available_project_attribute_ids`、`work_package_custom_field_ids`、`project_specific_value_custom_field_ids`。

### 限制

- 夹具 `custom_fields`/映射/限制表均为空，仅验证 `-1` 与错误路径，非空自定义字段命中、`form_configuration_attributes` 非空排除语义与管理员/非管理员非空可见差异未验证；动态自定义字段过滤器（`customFieldN`）未实现，仅返回不存在文案；`requiredDiskSpace` 非零排序未验证（夹具附件不属于 WikiPage/WorkPackage 且无仓库）；`userAction` 过滤器与 `select`/导出仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_projects_custom_field_and_disk_sort.py`（4 线程并发录制）；录制 `evidence/T04/reference/projects_custom_field_and_disk_sort_run1/2` 共 42 用例（200 17 + 400 25），两次 43 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/projects_custom_field_and_disk_sort.rs`（2 个测试覆盖 42 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dc. 用户列表状态/登录过滤器与分组排序（第一百零七批）

### 已实现

- 补全用户 `status` 过滤器校验：`=`/`!` 操作符白名单、空白值、重复值与非法状态错误聚合，状态字符串 `active`/`registered`/`locked`/`invited`/`deleted` 映射数值与 `users.status IN/NOT IN` 查询保持既有 SQL。
- 补全用户 `login` 过滤器校验：支持 `=`/`!`/`~`/`!~` 操作符与空白值错误（`Filters Username can't be blank.`），大小写敏感等值、`~`/`!~` 分词 ILIKE 与 NULL 包容语义复用既有实现。
- 用户排序新增 `group`（按 `group_users` 内连接用户组表 `lastname` 升/降序；过滤与排序同时生效时同样内连接，夹具无用户组返回空集合）、非法方向文案 `Orders Group is not set to one of the allowed values.`。
- 用户排序非法键 `customField1` 返回上游原文 `Orders Cf 1 does not exist.`。

### 限制

- 夹具无用户组（`group_users` 为空），`group` 排序仅覆盖空结果与错误路径；用户自定义字段过滤器与排序、`select` 投影、非管理员邮箱可见性等仍未实现/验证。

### 录制与验证

- 脚本 `tools/reference/record_users_status_login_group_sort.py`（4 线程并发录制）；录制 `evidence/T04/reference/users_status_login_group_sort_run1/2` 共 38 用例（200 25 + 400 13），两次 39 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/users_status_login_group_sort.rs`（2 个测试覆盖 38 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dd. 查询列表过滤器与排序错误（第一百零八批）

### 已实现

- `/api/v3/queries` 新增过滤器解析与查询：`project`（别名 `project_id`，标签 `Project`，IntegerListOptional 校验与 `=`/`!`/`*`/`!*`，响应键按输入保留 `project`/`project_id`）、`projectIdentifier`（标签 `Project identifier`，按当前用户可见项目 identifier 集合校验，`=`/`!` 且内连接语义排除全局查询）、`updatedAt`（标签 `Updated on`，datetime_past 绝对日期日界语义）、`id`（标签 `Id`，Numeric 校验与 `=`/`!`/`>=`/`<=`/`*`/`!*`）。
- 查询列表排序：任何 `sortBy` 键返回上游 `Orders {Name|ID|...} does not exist.`（`id` → `ID`，其他短语化键名）。
- 列表响应自链接按上游合并参数：`filters`（规范化 JSON）、`offset`、`pageSize` 按字母序拼接到 `/api/v3/queries?...`；分页参数保持忽略但仍回写链接。
- `project_filter_actor_ids` 扩展返回 `visible_project_identifiers`；仓储 `list_visible_queries` 接收 `QueryListFilters` 并在管理员/非管理员可见性条件上叠加过滤 SQL。

### 限制

- 夹具 28 条查询均为项目 1/2 查询（2 条全局查询），`projectIdentifier` 非空与内连接排除全局路径已验证；非管理员可见查询的非空场景、未知过滤器文案边界与 `sortBy` 多键/异常 JSON、自定义字段过滤未实现/未验证。

### 录制与验证

- 脚本 `tools/reference/record_queries_list_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/queries_list_filters_run1/2` 共 49 用例（200 31 + 400 18），两次 50 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/queries_list_filters.rs`（2 个测试覆盖 49 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2de. 成员关系列表扩展过滤器（第一百零九批）

### 已实现

- `/api/v3/memberships` 新增过滤器：
  - `entityType`（别名 `entity_type`，标签 `Entity`）：ListOptional 操作符 `=`/`!`/`*`/`!*`，允许值 `WorkPackage`/`ProjectQuery` 与 `-1` 规则；按 `members.entity_type` 生成条件（默认成员可见范围仍排除实体成员）。
  - `entityId`（别名 `entity_id`，响应规范键 `entity`，标签 `Entity`）：Numeric 严格整数校验与 `=`/`!`/`>=`/`<=`/`*`/`!*`，按 `members.entity_id` 过滤。
  - `onlyProjectMember`（标签 `Only project member`）与 `alsoProjectMember`（标签 `Also project member`）：BooleanListStrict 单值 `=`+`t`/`f` 校验（重复/非法/空白/操作符错误聚合），前者 `=t` 追加 `entity_type/entity_id IS NULL`，后者 `=t` 用同用户同项目其他项目成员 EXISTS、`=f` 取反。
  - `roleId`（别名 `role_id`，响应规范键 `role`，标签 `Role`）：ListOptional 校验按 `roles` 表 ID 集合，通过 `member_roles` EXISTS 语义（含 `!`/`*`/`!*` 的内连接 NULL 语义：`!*` 返回空）。
  - `principalType`（标签 `Member type`）：List 校验 `User`/`Group`/`PlaceholderUser`，`=`/`!` 通过 `users` 子查询按 `type` 过滤。
  - `createdAt`/`updatedAt`（标签 `Created on`/`Updated on`）：datetime_past 绝对日期 UTC 日界与错误文案。
- `project_filter_actor_ids` 扩展加载 `role_ids`；`parse_member_filters` 扩展 `MemberFilterSet` 字段与枚举；仓储成员列表 SQL 叠加对应条件。

### 限制

- 夹具默认成员列表排除唯一 WorkPackage 共享成员行（实体过滤 `=WorkPackage`/`*` 均验证为空路径）；`principalType` 无 Group/PlaceholderUser 样本；`roleId` 各成员单角色，多角色与 `!*` 空路径已按上游内连接语义覆盖；成员姓名/状态/组/阻塞过滤器与排序仍待续。

### 录制与验证

- 脚本 `tools/reference/record_memberships_list_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/memberships_list_filters_run1/2` 共 53 用例（200 31 + 400 22），两次 54 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/memberships_list_filters.rs`（2 个测试覆盖 53 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2df. 成员关系列表姓名、状态、组、主体过滤与排序（第一百一十批）

### 已实现

- `/api/v3/memberships` 新增过滤器：
  - `name`（标签 `Name`）：String 操作符 `=`/`!`/`~`/`!~`，按 `settings.user_format` 构造姓名表达式，忽略大小写与 unaccent；空白值返回 `Filters Name can't be blank.`，非法操作符返回 `is not set...`。
  - `anyNameAttribute`（别名 `any_name_attribute`，标签 `Name attributes`）：仅 `~`/`**`/`!~`；管理员（`view_user_email`）将邮箱纳入拼接，普通用户不含邮箱；`**` 不触发空白校验且按包含匹配。
  - `project`（别名 `project_id`）：IntegerListOptional，支持 `=`/`!`/`*`/`!*`、`global` 哨兵（始终附加 `project_id IS NULL` 并 OR 数值条件）、`-1` 与严格整数校验（`is not an integer.`、`can't be blank.`、`is invalid.`）。
  - `status`（标签 `Status`）：List `=`/`!`，允许 `active`/`registered`/`locked`/`invited`/`deleted`/`-1`，`-1` 映射 NULL 语义（`!` 遇 NULL 返回 0）。
  - `blocked`（标签 `Blocked`）：List `=`/`!`，允许 `blocked`/`-1`，按 `brute_force_block_after_failed_logins` 与 `brute_force_block_minutes` 生成暴力破解阻断条件。
  - `group`（标签 `Assignee's group`）：ListOptional，按 `group_users` 子查询过滤；夹具无组时仅 `-1` 合法，`!*` 返回全部。
  - `groupHierarchy`（别名 `group_hierarchy`，响应规范键 `groupHierarchy`）：ListOptional，夹具无组时复现 `NULL` 子查询语义（`!` 与 `-1` 均为空）；实现按 `group_details` 递归取后代组及其成员。
  - `principalId`（别名 `principal_id`/`principal`/`user`/`user_id`，响应规范键 `principal`，标签 `User or group`）：ListOptional，允许值为可见且未锁定的主体 ID、`me` 与 `-1`；`me` 映射当前用户 ID。
- `/api/v3/memberships` 新增排序：`name`（按主体类型与 `user_format` 的 CASE 排序）、`mail`（响应规范键 `email`，`NULLIF(mail,'') NULLS LAST`）、`status`（按主体 status）；`cf_<id>` 返回 `Orders Cf {id} does not exist.`。
- 仓储新增 `membership_filter_principals`（可见未锁定主体 ID 与 `view_user_email` 权限），成员列表查询按需内连接主体表；`parse_member_filters`/`parse_member_orders` 扩展对应字段与错误聚合。

### 限制

- 夹具无组/无全局成员，`group`/`groupHierarchy` 仅验证空组成员的 `*`/`!*`/`-1` 与非法值路径；`groupHierarchy` 递归 SQL 未有真实组样本验证。`blocked` 仅验证夹具未触发阻断的 `=`/`!` 与等级设置读取，未构造真实阻断用户。排序 `status` 夹具成员状态均为 active，仅验证排序键、方向与 id 回退；`name` 排序仅覆盖 firstname_lastname 默认格式。非管理员 `principalId` 以成员角色覆盖了 `me` 与不可见主体拒绝路径。

### 录制与验证

- 脚本 `tools/reference/record_memberships_filters_orders.py`（4 线程并发录制）；录制 `evidence/T04/reference/memberships_filters_orders_run1/2` 共 103 用例（200 67 + 400 36），两次 104 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/memberships_filters_orders.rs`（2 个测试覆盖 103 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dg. 角色列表过滤器完整校验与边界（第一百一十一批）

### 已实现

- `/api/v3/roles` 过滤器校验对齐上游 `Queries::Roles::Filters`：
  - `name`（String）：允许 `=`/`~`/`!`/`!~`，`**` 与 `*` 返回 `is not set...`，空白返回 `can't be blank.`；`!` 通过校验后复现上游 500 `InternalServerError`；`~`/`!~` 取首值 ILIKE 并转义 `%`/`_`，`=` 按全部值精确匹配（区分大小写且保留重复值）。
  - `type`/`unit`/`grantable`（List）：统一校验操作符、空白、重复值与允许值（`type` global/project、`unit` system/project、`grantable` 标签 `Grantable role` t/f，均接受 `-1`），错误按 operator/blank/invalid values 聚合；过滤按首值语义映射，`unit = -1` 匹配全部 ProjectRole（不过滤 builtin），`type`/`grantable` 的 `-1` 分别等同 project/false 分支。
- `RoleUnitFilter` 新增 `ProjectUnfiltered` 变体供 `unit=-1` 映射；既有 `allowsBecomingAssignee` 行为与录制保持不变。

### 限制

- 未构造 Group/PlaceholderUser 等额外角色或自定义角色权限变化样本；角色排序仍只覆盖 `Orders ID does not exist.` 与 malformed 路径；过滤器错误组合以夹具 12 条角色结果验证。

### 录制与验证

- 脚本 `tools/reference/record_roles_filters_ext.py`（4 线程并发录制）；录制 `evidence/T04/reference/roles_filters_ext_run1/2` 共 66 用例（200 38 + 400 27 + 500 1），两次 67 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/roles_filters_ext.rs`（2 个测试覆盖 66 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dh. 视图列表过滤与排序（第一百一十二批）

### 已实现

- `/api/v3/views` 新增：
  - `project` 过滤器（别名 `project_id`/`projectId`，响应键 `project`）：IntegerListOptional 操作符 `=`/`!`/`*`/`!*`，整数字面量校验（`is not an integer.`、`can't be blank.` 聚合），按 `queries.project_id` 过滤。
  - `type` 过滤器（标签 `Type`）：ListOptional 允许值 `Views::Gantt`/`Views::WorkPackagesCalendar`/`Views::WorkPackagesTable`/`Views::TeamPlanner`/`Views::Bim` 与 `-1`；按 `Views::X` → snake 数据库类型映射；`*`/`!*` 在有效值时分别匹配全部/空，遇到空值或 `-1` 复现上游 500；非法/重复/空白/操作符错误聚合。
  - `sortBy` 仅支持 `id` 升降序（默认/空列表 id 降序、规范化回写；未知键 `Orders {Name} does not exist.`、非法方向 `Orders ID is not set...`、malformed `sortBy` 文案）；分页链接携带规范化 `sortBy`。
- `ViewFilterSet`/`ViewTypeFilter` 与 `parse_view_filters`/`parse_view_orders`；`list_visible_views_page` 支持过滤与排序；`ViewsListView.sort_json` 回写 self/分页链接。

### 限制

- 夹具无 `Views::WorkPackagesCalendar`/`Views::Bim` 视图行（仅验证空结果）；非管理员可见视图非空路径与自有/全局/私有查询可见性仍未覆盖；视图写操作未实现。

### 录制与验证

- 脚本 `tools/reference/record_views_filters_orders.py`（4 线程并发录制）；录制 `evidence/T04/reference/views_filters_orders_run1/2` 共 57 用例（200 34 + 400 19 + 500 4），两次 58 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/views_filters_orders.rs`（2 个测试覆盖 57 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2di. 工作包集合列与高亮参数边界（第一百一十三批）

### 已实现

- `columns[]`/`c[]`/`column_names[]`：
  - 复刻 Rack 参数解析优先级 `columns` > `c` > `column_names`（括号别名任意出现顺序均按固定优先键）；非括号标量 `columns`/`c`/`column_names`（含括号后标量覆盖）返回 500；非括号后接括号数组触发 Rack 类型冲突，返回 400 `text/html; charset=UTF-8` 空体（带 `vary: Origin`、`x-content-type-options`、`x-frame-options`，无 CSP/link/cache-control）。
  - 列校验按存储名（`customField1`/`custom_field_1`/`cf_1` 均显示 `cf_1`，大小写与连字符/数字边界转 snake）去重后收集错误：单错误 400 `Invalid query column: ...`，多错误 422 `MultipleErrors` 嵌套 `_embedded.errors`；与高亮错误组合时高亮错误排在列错误前。
- `highlightedAttributes[]`/`highlightedAttributes`：
  - 括号值保留空字符串与重复项（空数组元素报 `Attribute(s) not highlightable: `，重复非法项保留重复文案）；非括号标量取末值，空标量忽略；括号后被非括号覆盖取标量（空标量清空高亮）；非括号后接括号同样触发 400 空体冲突。
  - 属性名按 WpPropertyNameConverter 规则转换（大小写、`due_date`/`dueDate`、href 末段），合法值仅 status/priority/dueDate；错误文案按 Ruby `capitalize` 保留 snake 下划线（如 `Bogus_1`、`Bogus_one`）。
- `ApiError` 新增 `MultipleErrors` 类型（422，`Multiple field constraints have been violated.`，嵌套错误列表序列化）；Web 错误响应支持 `_embedded.errors`，既有单错误响应字段顺序保持不变。

### 限制

- 仅覆盖列/高亮相关校验；与过滤器/分组/排序错误组合的多错误聚合未实现；动态自定义字段列（夹具无 custom_fields）、relation 类型动态列与其他查询参数（timelineVisible/valid_subset 等）未验证。

### 录制与验证

- 脚本 `tools/reference/record_work_package_columns_edges.py`（4 线程并发录制）；录制 `evidence/T04/reference/work_package_columns_edges_run1/2` 共 52 用例（200 20 + 400 22 + 500 5 + 422 5），两次 53 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_columns_edges.rs`（2 个测试覆盖 52 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dj. 版本列表过滤器完整校验与排序（第一百一十四批）

### 已实现

- `/api/v3/versions` 过滤器校验对齐上游：
  - `name`（String）：接受 `=`/`!`/`~`/`!~`，`**` 与 `*` 返回非法操作符；空白/空数组返回 `can't be blank.`；`~`/`!~` 取首值按 `LOWER(name)` LIKE（不转义 `%`/`_` 通配符，与上游一致），`=`/`!` 支持多值且保留重复值。
  - `status`/`sharing`（List）：统一操作符/空白/重复/允许值校验与 `operator ... and filter has invalid values.` 聚合；允许 `-1` 与多值（`status`: open/locked/closed；`sharing`: none/descendants/hierarchy/tree/system）。
- 排序 `sortBy`：仅 `id`/`name` 升降序与多键组合；空数组回退默认 id 降序且不回写 sortBy；未知键文案 `Orders Created on/Updated on/Cf {id}/{Humanized} does not exist.`，非法方向 `Orders ID/Name is not set...`。

### 限制

- 夹具 3 个版本均为 open/none 且描述为空；非 open 状态、非 none 共享、跨项目 sharing=system 非空结果、`shared_via_work_packages` 路径与可见性边界仍未覆盖；排序仅夹具 3 版本验证。

### 录制与验证

- 脚本 `tools/reference/record_versions_filters_orders.py`（4 线程并发录制）；录制 `evidence/T04/reference/versions_filters_orders_run1/2` 共 69 用例（200 37 + 400 32），两次 70 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/versions_filters_orders.rs`（2 个测试覆盖 69 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dk. 新闻列表过滤与排序校验（第一百一十五批）

### 已实现

- `/api/v3/news` 过滤器对齐 `Queries::News::Filters::ProjectFilter`：`project`（别名 `project_id`/`projectId`，响应键 `project`）IntegerListOptional，支持 `=`/`!`/`*`/`!*` 与 `-1`；严格整数校验（`is not an integer.`、`can't be blank.` 聚合），按 `news.project_id` 过滤。
- 排序 `sortBy`：支持 `id`/`created_at`/`updated_at` 升降序与多键组合；空数组回退默认 id 降序且不回写；规范化 `createdAt`/`updatedAt`；未知键文案 `Orders Created on/Updated on/Cf {id}/{Humanized} does not exist.`，非法方向 `Orders ID/Created on/Updated on is not set...`；分页链接携带排序。
- `NewsFilterSet.project` 改为复用 `MemberListFilter`，移除旧 `NewsProjectFilter`；`parse_news_filters`/`parse_news_orders` 与仓储 `list_news_page` 接入统一列表过滤辅助。

### 限制

- 夹具仅 2 条新闻（项目 1/2），排序时间字段仅覆盖该两条样本；`manage_news` 仅管理员路径沿用既有；复杂 Markdown 描述与其他新闻过滤器仍未实现。

### 录制与验证

- 脚本 `tools/reference/record_news_filters_orders.py`（4 线程并发录制）；录制 `evidence/T04/reference/news_filters_orders_run1/2` 共 41 用例（200 25 + 400 16），两次 42 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/news_filters_orders.rs`（2 个测试覆盖 41 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dl. 共享成员列表过滤与排序（第一百一十六批）

### 已实现

- `/api/v3/shares` 列表接入 `MemberQuery` 过滤与排序（复用成员列表解析/校验）：
  - 过滤：`project`/`entityType`/`entityId`/`onlyProjectMember`/`alsoProjectMember`/`roleId`/`principalType`/`createdAt`/`updatedAt`/`name`/`status`/`blocked`/`group`/`groupHierarchy`/`principalId` 及任意组合，校验/规范化键/错误文案与 `/api/v3/memberships` 一致。
  - 排序：`id`/`createdAt`/`updatedAt`/`name`/`mail`（规范化 `email`）/`status`；空数组回退默认 id 降序且不回写；`Orders ID ...`、`Orders Cf {id} ...` 等错误文案；分页链接携带规范化 filters/sortBy。
- 仓储抽取共享辅助 `apply_member_filter_set`/`member_query_needs_principal` 供成员与共享列表复用；共享列表查询在可见范围/非继承角色条件下叠加过滤与主体连接排序。

### 限制

- 夹具仅 1 条非继承 WorkPackage 共享（id 5）；其他实体类型、多角色/继承角色、Group/PlaceholderUser 主体与写操作仍未覆盖；过滤结果多为 0/1 命中。

### 录制与验证

- 脚本 `tools/reference/record_shares_filters_orders.py`（4 线程并发录制）；录制 `evidence/T04/reference/shares_filters_orders_run1/2` 共 72 用例（200 60 + 400 12），两次 73 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/shares_filters_orders.rs`（2 个测试覆盖 72 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dm. 集合导出扩展名与项目工作包路径别名（第一百一十七批）

### 已实现

- 复刻上游 API 格式扩展名行为：`/api/v3/projects.csv|.xls|.pdf|.atom`、`/api/v3/work_packages.csv|.xls|.pdf|.atom`、`/api/v3/workspaces/{id}/work_packages.*` 与新增 `/api/v3/projects/{id}/work_packages` 路径别名及其 `.csv|.xls|.pdf|.atom` 变体，均返回与无扩展名完全相同的 HAL JSON（自链接不带扩展名）；`/api/v3/projects/{id}/work_packages` 支持数字 id 与 identifier，权限/过滤/排序与 workspaces 路径一致。
- 暴露并修正工作包集合两处校验文案：`filters`/`sortBy` JSON 解析错误按 Ruby JSON 解析错误输出（如 `unexpected token 'notjson' at line 1 column 1`）；未知排序键输出 `Can't sort by column: {name}`（覆盖全局/工作区/项目别名路径）。
- 说明：上游 API 的 `.csv`/`.xls` 导出链接实际返回 HAL JSON（非二进制 CSV/XLS），本批按原版逐字节复刻。

### 限制

- 未实现 `.json` 扩展名对应的 `application/json` Content-Type 差异与任意未知扩展名的通配行为；仅覆盖 API 文档链接中的 `.csv/.xls/.pdf/.atom`。
- `/api/v3/projects/{id}/work_packages` 之外的其他历史无前缀路径别名未复核。

### 录制与验证

- 脚本 `tools/reference/record_collection_export_extensions.py`（4 线程并发录制）；录制 `evidence/T04/reference/collection_export_extensions_run1/2` 共 40 用例（200 26 + 400 5 + 401 5 + 404 4），两次 41 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/collection_export_extensions.rs`（2 个测试覆盖 40 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dn. 重复会议列表过滤与排序（第一百一十八批）

### 已实现

- `/api/v3/recurring_meetings` 过滤器：
  - `project`（别名 `project_id`/`projectId`，响应键 `project`）：IntegerListOptional `=`/`!`/`*`/`!*`，严格整数/空白错误聚合，按 `recurring_meetings.project_id` 过滤。
  - `authorId`（别名 `author`/`author_id`，响应键 `author`，标签 `Author`）：仅 `=`，整数字面量与空白/非法操作符聚合（`!`/`*`/`!*` 按上游返回 `is not set...`；`!`+空白同时报 blank/not integer），按 `author_id IN (...)` 过滤。
- `sortBy` 支持 `id`/`start_time`/`created_at` 升降序与多键；默认/空数组保持 `start_time ASC, id ASC` 且不回写；规范化 `startTime`/`createdAt`；错误文案 `Orders ID/Start time/Created on/Cf {id}`；分页链接携带 filters/sortBy。

### 限制

- 夹具仅 1 条重复会议（id 1，author 4），过滤与排序结果均为 0/1 命中；非管理员可见性样本有限；作者过滤 `available_operators` 仅 `=` 语义已覆盖，其余过滤/写操作未实现。

### 录制与验证

- 脚本 `tools/reference/record_recurring_meetings_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/recurring_meetings_filters_run1/2` 共 50 用例（200 28 + 400 22），两次 51 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/recurring_meetings_filters.rs`（2 个测试覆盖 50 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2do. 通知列表过滤器校验与排序（第一百一十九批）

### 已实现

- `/api/v3/notifications` 过滤器（APIV3FiltersParser 语义：多键对象仅取首个键、标量/数值 values 按 Ruby `Array#to_s` 归一、缺失/null operator 与非法类型区分）：
  - `id`（标签 `Id`，别名经属性名转换如 `ID`/`id_id`）：List 仅 `=`/`!`，允许值仅 `-1`（夹具通知为空），空白/非法/重复与操作符错误聚合；混入空白值的可过校验请求复现运行时 500。
  - `project`（别名 `projectId`/`project_id`/`Project`/`projectIdId`，响应键 `project`）：IntegerListOptional `=`/`!`/`*`/`!*`，Ruby Integer 字面量（空白、正号、下划线）与空白/非法聚合，非整数操作符跳过数值校验。
  - `reason`（别名 `reasonId`/`ReasonID`，响应键 `reason`）：List 13 个原因键 + `-1`，多值/重复/空白/错误聚合；任何 `-1` 或混入空白值复现上游 where 500。
  - `readIAN`（别名 `readIan`/`read_ian`/`ReadIAN`/`readIanId`，响应键 `readIan`，标签 `Read in-app`）：BooleanListStrict 仅 `=`/`!`，`t`/`f`/`-1`，单值限制与错误顺序（`filter has invalid values. and only one value allowed`）；`=` `-1` 或混入空白 500，`!` `-1` 200。
  - `resourceType`（别名 `resource_type`/`ResourceTypeId`，响应键 `resourceType`，标签 `Resource type`）：List 仅 `WorkPackage` + `-1`，重复/非法/空白与错误聚合。
  - `resourceId`（别名 `resource`/`resource_id`/`Resource`/`ResourceID`，响应键 `resource`，标签 `Resource`）：List 按当前用户可见工作包动态候选校验（admin/member/share/outsider 差异已录）+ `-1`，重复/非法/空白；混入空白 500。
  - 未知键（`bogus_key`/`customField1`/`cf_1` 等）沿用 Rails humanize（含 `_id` 去尾、首字母大写），重复规范键后者替换并移动到末尾。
- `sortBy` 支持 `id`/`created_at`/`updated_at`/`project`/`reason`/`read_ian` 全量键升降序与多键（别名规范化、重复键末值生效、空数组/空对象不回写）；错误文案 `Orders ID/Created on/Updated on/Project/Reason/Read ian/...`；多过滤器/多排序错误按顺序聚合为 422 MultipleErrors（单错误仍 400）；`filters`/`sortBy` 畸形优先级与 `The query parameter '...' is missing or malformed.` 对齐。
- Web 分页链接回写 `filters`/`sortBy`（含过滤顺序与规范化键）。

### 限制

- 夹具 notifications 表为空，列表响应元素始终为空；仅验证过滤校验、链接规范化、排序键与错误路径，非空 Notification 元素、detailsSchemas、非空通知行的过滤/排序 SQL 结果未验证。
- 通知单条 404、read_ian/unread_ian 写操作与 details 子资源未在本批实现。

### 录制与验证

- 脚本 `tools/reference/record_notifications_filters_orders.py`（4 线程并发录制）；录制 `evidence/T04/reference/notifications_filters_orders_run1/2` 共 236 用例（200 92 + 400 124 + 401 1 + 422 7 + 500 12），两次 237 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/notifications_filters_orders.rs`（2 个测试覆盖 236 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dp. 占位用户列表过滤与排序（第一百二十批）

### 已实现

- `/api/v3/placeholder_users` 过滤器（复用 APIV3FiltersParser 首键语义与 RawValue 保序解析、Rails 属性名转换与 humanize）：
  - `name`（别名 `nameId`/`Name`，响应键 `name`，标签 `Name`）：String 策略 `=`/`~`/`!`/`!~`，空白/仅空白值错误聚合，多值与重复/混合空白原样回写。
  - `anyNameAttribute`（别名 `any_name_attribute`/`anyNameAttributeId`，响应键 `anyNameAttribute`，标签 `Name attributes`）：允许 `~`/`**`/`!~`（`=`/`!`/`*` 拒绝）；`~`/`!~` 校验非空，`**` 沿用上游跳过 presence 且空 values 列表复现运行时 500。
  - `group`（别名 `groupId`/`Group`/`group_id`，响应键 `group`，标签 `Group`）：ListOptional `=`/`!`/`*`/`!*`，夹具无 Group 故仅 `-1` 允许，重复/非法/空白与混合空白行为对齐。
  - `status`（别名 `statusId`/`status_id`，响应键 `status`，标签 `Status`）：List `=`/`!`，允许 `active`/`registered`/`locked`/`invited`/`deleted` + `-1`，重复/非法/空白与错误聚合。
  - `hasUserFilter`（别名 `has_user_filter`/`hasUserFilterId`，响应键 `hasUserFilter`，标签 `Criteria`）：BooleanList 仅 `=`/`!`，`t`/`f`/`-1`，单值限制与错误顺序，`-1`/混合空白均 200。
  - 未知键 Rails humanize（`customField1`/`cf_1` → `Cf 1`、`bogusKey` → `Bogus key`），重复规范键替换并移至末尾。
- `sortBy` 支持 `id`/`name`/`created_at`/`updated_at`/`group` 升降序与多键（别名规范化、重复键末值生效、空数组/空对象不回写）；错误文案 `Orders ID/Name/Created on/Updated on/Group/...`；单/多错误 400/422 聚合与 `filters`/`sortBy` 畸形优先级对齐；Web 分页链接回写 `filters`/`sortBy`。

### 限制

- 夹具无 Group 与 PlaceholderUser 行，列表响应元素始终为空；仅验证过滤校验、链接规范化、排序键与错误路径，非空占位用户表示、全局角色/非空分组过滤结果与 SQL 排序结果未验证。
- `sortBy` 多键 JSON 对象顺序沿用既有 `serde_json` 字典序；占位用户写操作与成员管理路径未在本批实现。

### 录制与验证

- 脚本 `tools/reference/record_placeholder_users_filters_orders.py`（4 线程并发录制）；录制 `evidence/T04/reference/placeholder_users_filters_orders_run1/2` 共 193 用例（200 85 + 400 99 + 401 1 + 422 4 + 500 4），两次 194 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/placeholder_users_filters_orders.rs`（2 个测试覆盖 193 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dq. 标签名称过滤与排序（第一百二十一批）

### 已实现

- `/api/v3/labels` 过滤器（复用 APIV3FiltersParser/RawValue 解析与 Rails 属性名转换/humanize）：
  - `name`（别名 `nameId`/`Name`/`name_id`，响应键 `name`，标签 `Name`）：仅 `~`/`**`/`!~`（`=`/`!`/`*` 拒绝）；`~`/`!~` 校验非空，`**` 跳过 presence 且空 values 复现 500；SQL 按 `name ILIKE`/`NOT ILIKE` 大小写不敏感过滤并对 `\`/`%`/`_` 做 LIKE 字面量转义，默认 `LOWER(name) ASC, id DESC` 排序并支持过滤后分页与 total 计数。
  - 未知键沿用 Rails humanize（`name_id_id` 去一个 `_id` 后显示 `Name`、`id` → `ID`、`created_at`/`updated_at` → `Created on`/`Updated on`、`customField12` → `Cf 12`）。
- `sortBy`：LabelQuery 未注册任何排序键，任意非空排序产生 `Orders ... does not exist.`（`id` → `ID`、`created_at`/`updated_at` → `Created on`/`Updated on` 等）并支持方向校验/重复键去重/多错误 400/422 聚合；空数组/空对象不回写；畸形优先级与 `filters`/`sortBy` 对齐；Web 分页链接回写 `filters`/`sortBy`。

### 限制

- 夹具 5 条标签样本覆盖实际过滤与分页结果；无分组/多角色可见性差异、非管理员邮箱权限、标签写操作与更多 LabelQuery 过滤器/排序键（上游未注册）未验证。
- `sortBy` 多键 JSON 对象顺序沿用既有 `serde_json` 字典序；标签详情与其他写接口不在本批范围。

### 录制与验证

- 脚本 `tools/reference/record_labels_filters_orders.py`（4 线程并发录制）；录制 `evidence/T04/reference/labels_filters_orders_run1/2` 共 132 用例（200 41 + 400 81 + 401 1 + 403 1 + 422 4 + 500 4），两次 133 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/labels_filters_orders.rs`（2 个测试覆盖 132 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dr. 时间条目列表过滤器校验与排序（第一百二十二批）

### 已实现

- `/api/v3/time_entries` 过滤器（复用 APIV3FiltersParser/RawValue 与通用错误聚合，另实现 `created_on`/`updated_on` → `created_at`/`updated_at` 单向转换）：
  - `user`（别名 `userId`/`user_id`/`user_id_id`，响应键 `user`，标签 `User`）：ListOptional `=`/`!`/`*`/`!*`，候选为 `me` + 当前用户可见项目成员 user_id + `-1`（admin/member/outsider 集合差异已录）；重复/非法/空白校验；`=`/`!` 含空白值复现运行时 500。
  - `entityId`（别名 `entity_id`，响应键 `entity`，标签 `Logged for`）：Integer 策略 `=`/`!`/`>=`/`<=`/`*`/`!*`，Ruby 整数字面量（空白、`+`、下划线）与空白/非法聚合。
  - `entityType`（别名 `entity_type`/`entityTypeId`，响应键 `entityType`，标签 `Entity`）：ListOptional 仅 `WorkPackage`/`Meeting` + `-1`，重复/非法/空白与错误聚合。
  - `project`（别名 `projectId`/`project_id`/`Project`/`project_id_id`，响应键 `project`，标签 `Project`）：IntegerListOptional `=`/`!`/`*`/`!*`，整数与空白错误聚合。
  - `spentOn`（别名 `spent_on`/`spentOnId`，响应键 `spentOn`，标签 `Date`）：Date 策略 13 个操作符（`=d`/`<>d`/`>d`/`<d`、`t`/`w`/`t+`/`t-`/`>t+`/`<t+`/`>t-`/`<t-`、`!*`），Ruby 日期解析校验与 `is not a valid date.`；单边界日期首值空白复现 500。
  - `createdAt`/`updatedAt`（别名 `created_at`/`updated_at`/`created_on`/`updated_on`/`createdOn`/`updatedOn`，响应键 `createdAt`/`updatedAt`，标签 `Created on`/`Updated on`）：DateTimePast 9 个操作符（无 `!*`/`t+`），`is not a valid date time.` 与相对操作符整数校验；`=d` 首值空白复现 500。
  - `activity`（别名 `activityId`/`activity_id`/`activity_id_id`，响应键 `activity`，标签 `Activity`）：ListOptional，候选为共享 TimeEntryActivity ID + `-1`，重复/非法/空白校验。
  - `ongoing`（响应键 `ongoing`，标签 `Ongoing`）：BooleanList 仅 `=`/`!`，`t`/`f`/`-1`，单值限制与错误顺序；`=` `-1` / 混入空白、`!` 多值复现 500，`!` `-1` 200。
  - 未知键 Rails humanize（`id`→`ID`、`spentTime`→`Spent time`、`workPackage`→`Work package` 等），重复规范键替换并移至末尾。
- `sortBy` 支持 `id`/`hours`/`spent_on`/`created_at`/`updated_at` 及 `spentOn`/`createdAt`/`updatedAt`/`createdOn`/`updatedOn` 归一化，多键、重复键去重、方向校验与错误文案 `Orders ID/Hours/Spent on/Created on/Updated on/...`；单/多错误 400/422 聚合与畸形优先级对齐；Web 分页链接回写 `filters`/`sortBy`；同时修正时间条目响应严格不携带 `service-desc` Link 头。

### 限制

- 夹具无时间条目行，列表响应元素恒为空；仅验证过滤校验、链接规范化、排序键、候选项集合与错误路径，非空 TimeEntry 元素、真实过滤/排序 SQL 结果、详情/活动类型与写操作未验证。
- `sortBy` 多键 JSON 对象顺序沿用既有 `serde_json` 字典序；Ruby Date/DateTime 解析仅覆盖常见 ISO/斜杠/短日期与带时区时间格式。

### 录制与验证

- 脚本 `tools/reference/record_time_entries_filters_orders.py`（4 线程并发录制）；录制 `evidence/T04/reference/time_entries_filters_orders_run1/2` 共 320 用例（200 155 + 400 149 + 401 1 + 422 3 + 500 12），两次 321 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/time_entries_filters_orders.rs`（2 个测试覆盖 320 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ds. 用户组列表过滤与排序（第一百二十三批）

### 已实现

- `/api/v3/groups` 过滤器：GroupQuery 未注册过滤器，任意过滤键按 APIV3FiltersParser/RawValue 首键解析、Rails 属性名转换与 humanize（`id`→`ID`、`created_on`→`Created on`、`customField1`→`Cf 1`、`group_id`→`Group`）报 `Filters ... filter does not exist.`，重复规范键替换、多过滤/过滤+排序错误按顺序聚合 400/422。
- `sortBy` 支持 GroupQuery DefaultOrder 的 `id`/`created_at`/`updated_at`（别名 `ID`/`createdAt`/`updatedAt`），多键、重复键末值去重、方向校验与小写化、空数组/空对象不回写；错误文案 `Orders ID/Created on/Updated on/...`；`created_on`/`createdOn`/`updated_on`/`updatedOn` 因无注册过滤上下文保持未知键原文案；Web 分页链接回写 `filters`/`sortBy`。

### 限制

- 夹具无 Group 行，列表响应元素恒为空；仅验证过滤/排序校验、链接规范化与权限/错误路径，非空 Group 元素与全局角色路径未验证。
- `sortBy` 多键 JSON 对象顺序沿用既有 `serde_json` 字典序；用户组写操作与成员管理未在本批范围。

### 录制与验证

- 脚本 `tools/reference/record_groups_filters_orders.py`（4 线程并发录制）；录制 `evidence/T04/reference/groups_filters_orders_run1/2` 共 80 用例（200 17 + 400 57 + 401 1 + 403 2 + 422 3），两次 81 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/groups_filters_orders.rs`（2 个测试覆盖 80 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dt. 阶段定义列表过滤与排序校验（第一百二十四批）

### 已实现

- `/api/v3/project_phase_definitions` 过滤器：PhaseDefinitionQuery 未注册过滤器，任意过滤键按 APIV3FiltersParser/RawValue 首键解析、Rails 属性名转换与 humanize（`id`→`ID`、`created_on`→`Created on`、`customField1`→`Cf 1`、`projectId`→`Project`）报 `Filters ... filter does not exist.`，重复规范键替换、多过滤/过滤+排序错误按顺序聚合 400/422。
- `sortBy`：PhaseDefinitionQuery 未注册排序键，任意非空排序均报 `Orders ... does not exist.`（`id`→`ID`、`created_at`/`createdAt`/`created_on` → `Created on`、`updatedAt` → `Updated on`、`position` → `Position` 等），支持方向校验错误聚合、重复键末值去重、空数组/空对象不回写与多键 422；Web 分页链接回写 `filters`/`sortBy`。
- 权限：沿用 view_project_phases/select_project_phases 校验（admin/member 成功、outsider 403、匿名 401），授权先于过滤校验。

### 限制

- 夹具 4 条阶段定义覆盖分页与默认顺序；非活跃阶段、非管理员带 view_project_phases 项目样本与非空过滤/排序 SQL 结果未验证（上游未注册过滤器与排序）。
- `sortBy` 多键 JSON 对象顺序沿用既有 `serde_json` 字典序；阶段定义写操作不在本批范围。

### 录制与验证

- 脚本 `tools/reference/record_phase_definitions_filters_orders.py`（4 线程并发录制）；录制 `evidence/T04/reference/phase_definitions_filters_orders_run1/2` 共 82 用例（200 5 + 400 68 + 401 1 + 403 1 + 422 7），两次 83 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/phase_definitions_filters_orders.rs`（2 个测试覆盖 82 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2du. 会议列表排序与 project 过滤（第一百二十五批）

### 已实现

- `/api/v3/meetings` `project` 过滤器（别名 `projectId`/`project_id`/`Project`/`projectIdId`，响应键 `project`，标签 `Project`）：IntegerListOptional `=`/`!`/`*`/`!*`，Ruby 整数字面量与空白/非法/重复键替换聚合；仓储按 `m.project_id` 过滤并保持默认 `id DESC` 与分页。
- `sortBy` 支持 MeetingQuery DefaultOrder 的 `id`/`start_time`（别名 `ID`/`startTime`），多键、重复键末值去重、方向小写化校验、空数组/空对象不回写与 400/422 聚合；SQL 使用 `order_by_sql`（`start_time` 排序追加 `id DESC` 兜底）；Web 分页链接回写 `filters`/`sortBy`。
- 未知过滤/排序键按 APIV3FiltersParser/Rails humanize 报错，畸形优先级对齐；修正会议成功/错误/鉴权响应严格不携带 `service-desc` Link 头。

### 限制

- MeetingQuery 其余过滤器（`time`/`attended_user_id`/`invited_user_id`/`author_id`/`dates_interval`/`type`/`title`/`state`）尚未实现，仍按未知过滤器拒绝；`time` 依赖当前时间且夹具会议日期临近当前日期，未纳入持久录制。
- 其余过滤器 SQL 语义、会议大纲与写操作未在本批范围；`sortBy` 多键 JSON 对象顺序沿用既有 `serde_json` 字典序。

### 录制与验证

- 脚本 `tools/reference/record_meetings_sort_project.py`（4 线程并发录制）；录制 `evidence/T04/reference/meetings_sort_project_run1/2` 共 101 用例（200 41 + 400 55 + 401 1 + 422 3 + 500 1），两次 102 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/meetings_sort_project.rs`（2 个测试覆盖 101 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dv. 会议列表其余过滤器（第一百二十六批）

### 已实现

- `/api/v3/meetings` 补齐 MeetingQuery 其余过滤器（沿用 APIV3FiltersParser/RawValue、Rails 属性名转换、重复规范键后者替换并移至末尾）：
  - `title`（别名 `titleId`，响应键 `title`，标签 `Title`）：Text `~`/`!~`；首值按空白分词后分别对 `meetings.title` 与 `recurring_meetings.title` 做 ILIKE AND（`%`/`_`/`\` 字面量转义），两表 OR；`!~` 为 `NOT COALESCE(... OR ..., FALSE)`；`["","week"]` 等首值空白复现运行时 500；仓储按需 `LEFT JOIN recurring_meetings`。
  - `state`（别名 `stateId`，响应键 `state`，标签 `Meeting status`）：List `=`/`!`，允许 `0`/`1`/`3`/`5`/`-1`（名称值非法、重复/空白/非法值 `filter has invalid values.`）；`=` 含 `-1` 使用 `(m.state IS NULL OR m.state IN (...))`，`!` 为 `(m.state IS NULL OR m.state NOT IN (...))`；含空白值复现运行时 500。
  - `type`（别名 `typeId`，响应键 `type`，标签 `Part of a meeting series`）：BooleanList `=`/`!`，`t`/`f`/`-1`，单值限制与错误顺序；按 values 是否含 `t` 切换 `m.recurring_meeting_id IS NOT NULL/NULL`（忽略操作符）。
  - `author_id`（别名 `author`/`authorId`/`author_id_id`，响应键 `author`，标签 `Author`）：仅允许 `=`（其余操作符 `is not set to one of the allowed values.`），底层 IntegerListOptional 的 `!` 仍执行值/空白校验；原始值经 Ruby Integer 转换与 `visible_principal_ids` 可见主体过滤、去重升序后校验与回写链接（admin 全部 `status<>5`，非管理员可见项目成员/自身/同组）。
  - `attended_user_id`/`invited_user_id`（别名 `attendedUserId`/`attendedUser`/`attended_user_id_id` 等，响应键 `attendedUser`/`invitedUser`，标签 `Attended user`/`Invited user`）：IntegerListOptional `=`/`!`/`*`/`!*`，可见主体过滤/去重升序；SQL 使用 `EXISTS`/`NOT EXISTS` 子查询 `meeting_participants`（`=` IN、`!` 仅首个可见 ID、`*` 存在 attended/invited 行、`!*` 不存在）。
  - `dates_interval`（别名 `datesInterval`/`dates_interval_id`，响应键 `datesInterval`，标签 `Date range`）：DateInterval 仅 `<>d`，全部非空值按 Ruby Date 解析校验（非法/不存在日期 `is not a valid date.`）；两端使用 UTC 当日 `23:59:59.999999+00` 闭区间 SQL；值不足两个或前两值任一空白复现运行时 500，多于两个仅用前两个。
  - `time`（别名 `timeId`，响应键 `time`，标签 `Start time`）：仅允许 `upcoming`/`past`，其他/缺失/空白操作符报 `is not set to one of the allowed values.`；值忽略；SQL 分别实现 `m.start_time < NOW()` 与 `m.start_time + (m.duration * interval '1 hour') >= NOW()`（结果依赖当前时间，未纳入持久录制）。
- 校验顺序对齐：过滤项依次操作符允许性→值是否空白→策略值校验（列表非法值/单值限制、日期合法性），再排序项；单错误 400、多错误 422，畸形 `filters` 优先于畸形 `sortBy`；已知过滤器非字符串 operator 复现 500；状态/标题/日期区间的运行时 500 仅在全部校验通过后触发。

### 限制

- `time` 的 `upcoming`/`past` 有效结果取决于当前时间（夹具会议日期临近当前时间），仅录制校验错误路径；SQL 语义已实现但未纳入持久逐字节对照。
- 标题分词采用空白切分并忽略首值内部前导空白边界样本；Ruby Date 解析仅覆盖常见日期格式；夹具无 Group 行，非管理员可见主体仅以成员/共享/外部账号验证，未覆盖真实组扩张。

### 录制与验证

- 脚本 `tools/reference/record_meetings_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/meetings_filters_run1/2` 共 199 用例（200 97 + 400 92 + 422 2 + 500 8），两次 200 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/meetings_filters.rs`（2 个测试覆盖 199 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dw. 周期会议发生实例 open/cancelled（第一百二十七批）

### 已实现

- `GET /api/v3/recurring_meetings/{id}/occurrences/open` 与 `/occurrences/cancelled`：
  - 复用 RecurringMeeting.visible 可见性（项目 active + `meetings` 模块 + `view_meetings` 权限）；member/outsider/共享用户与缺失/0/-1 id 返回不带 service-desc Link 的 404；匿名/无效令牌/过期/删除/锁定令牌返回 401 且不带 Link。
  - 路由 `:id` 先于鉴权按 Ruby `Integer(value, 10)` 语义解析（接受前后空白、正号、前导零、`0d` 前缀与数字间单下划线；非法返回 400 `Bad request: id is invalid` 且不带 Link；路径段含 `.` 时按未匹配路由交由 fallback 返回带 Link 的 404/401）；`open`/`cancelled` 尾部斜杠均 200；查询参数（pageSize/offset/limit/filters/sortBy）忽略。
  - `open` 返回 `recurring_meeting_id` 关联、`template=false`、`recurrence_start_time IS NOT NULL` 且 `state <> 4` 的会议，`cancelled` 返回 `state = 4`；元素为 `MeetingOccurrence`（`_type`/`startTime` 按 UTC 秒级 ISO8601/`state`/`_links` self、meeting、recurringMeeting），集合为不分页 `Collection`（`_type/total/count/_embedded/_links`，self 为规范无尾斜杠路径），响应不带 service-desc Link。
  - 夹具 open 命中 5 条（会议 2–6，state=open），cancelled 为空集合。

### 限制

- `occurrences/upcoming` 与 `occurrences/past`（含 `limit` 参数校验、按当前时间生成的日程、IceCube 频率/结束条件与 persisted 合并逻辑）尚未实现；`occurrences/{start_time}` 的 POST 初始化与 DELETE 取消写操作属后续范围。
- 夹具无 cancelled 状态会议，非空 cancelled 元素、closed/draft/in_progress 状态输出与真实分页/排序未验证（查询参数按上游忽略）。

### 录制与验证

- 脚本 `tools/reference/record_meeting_occurrence_subresources.py`（4 线程并发录制）；录制 `evidence/T04/reference/meeting_occurrence_subresources_run1/2` 共 52 用例（200 14 + 400 6 + 401 11 + 404 21），两次 53 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/meeting_occurrence_subresources.rs`（2 个测试覆盖 52 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dx. 周期会议发生实例 upcoming/past（第一百二十八批）

### 已实现

- `GET /api/v3/recurring_meetings/{id}/occurrences/upcoming` 与 `/occurrences/past`：
  - 复用 RecurringMeeting.visible；认证/可见性/错误响应与 open/cancelled 一致（不带 service-desc Link）；路径 `:id` 使用同一 Ruby `Integer(value, 10)` 解析（含点路径交 fallback，非数字先于鉴权返回 400 `Bad request: id is invalid`）。
  - `upcoming` 声明 `limit` 可选参数（默认 20）：在鉴权/可见性之前校验，支持前后空白/正号/前导零/`0d`/单下划线；重复标量取末值；`limit[]=...` 返回 400 `Bad request: limit is invalid`；标量后出现数组参数复现 Rack ParameterTypeError 的空 body HTML 400；`limit` 与 `:id` 同时非法组合文案为 `Bad request: limit is invalid, id is invalid`；`limit=` 空值按默认 20；负 limit 通过校验后先鉴权/可见性，可见时返回 500。
  - `upcoming` 过滤 persisted upcoming（`template=false`、`start_time + duration >= NOW()`、`recurrence_start_time` 非空）并按 `recurrence_start_time` 索引；未取消 persisted 时间集合参与去重，`limit` 仅限制日程计算数量，再与 persisted 合并升序输出；计划实例 state=`planned` 且无 meeting 链接。日程生成 SQL 支持 daily/weekly/monthly_day_of_month/monthly_nth_weekday（含 Europe/Berlin 时区与夏令时切换、specific_date/iterations/never 结束条件；working_days 采用周一至周五近似）。
  - `past` 返回 `recurrence_start_time < NOW()` 且 `state <> 4` 的 persisted 实例（按 `recurrence_start_time DESC`），忽略全部查询参数；self 链接为规范无尾斜杠路径。
  - 因结果依赖当前时间，有效 upcoming/past 响应未纳入持久录制；2026-12-19 以临时逐字节对照验证 default/limit 0/1/2/100/重复/空值、past default 及错误路径共 37 项与参照一致（含夏令时切换后的 16:14:32Z 与 24 条结果）。

### 限制

- 有效 `upcoming`/`past` 响应依赖当前时间与夹具日期，未纳入持久录制；`working_days` 未读取 settings/non_working_days 精确例外，仅按周一至周五近似；IceCube 极端月度/结束条件边界未逐项录制。
- `occurrences/{start_time}` 的 POST 初始化与 DELETE 取消写操作未实现。

### 录制与验证

- 脚本 `tools/reference/record_meeting_occurrence_schedule.py`（4 线程并发录制）；录制 `evidence/T04/reference/meeting_occurrence_schedule_run1/2` 共 64 用例（400 23 + 401 15 + 404 20 + 500 6），两次 65 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/meeting_occurrence_schedule.rs`（2 个测试覆盖 64 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dy. 工作包可添加监听者 UserQuery 过滤与排序（第一百二十九批）

### 已实现

- `GET /api/v3/work_packages/{id}/available_watchers` 补齐 UserQuery 查询参数（模型 User，复用 users 列表的解析/校验）：
  - `filters`：支持 name/anyNameAttribute/status/login/member/group/blocked 等既有用户过滤器（别名、操作符、空白/非法/重复错误文案与 users 列表一致），链接回写规范化键（member→membership 等）。
  - 复现上游 `addable_watcher_users` 作用域合并语义：成员过滤器（member/membership 的 `=`/`!`/`*`/`!*`）在 available_watchers 上不改变结果（基础作用域 id 约束覆盖同列 hash 条件），其余过滤条件正常与项目成员/共享成员作用域取交集。
  - `sortBy`：支持 UserQuery 默认/姓名/组/自定义字段顺序（id/login/admin/email(mail)/firstname/lastname/name/createdAt/lastLoginOn/group 等），别名 email↔mail、createdAt/lastLoginOn；重复键末值生效；空数组不回写 sortBy；错误文案使用 Rails humanized 空格形式（如 `Orders First name does not exist.`）；非法/未知/自定义字段排序报错对齐。
  - 分页链接 self/jumpTo/changeSize/previous/next 回写 filters 与 sortBy；权限/可见性（工作包专用 404、403、401）先于查询参数校验；畸形 filters/sortBy 优先级对齐。
- 重构 store：抽取 `apply_user_list_filters`、`user_list_join_sql`、`user_list_order_sql`、`brute_force_settings` 供 users 列表与 available_watchers 共用。

### 限制

- `select` 投影未实现（上游 `select=id,name` 返回指定 400 列表，`select=*`/`select=total` 有动态 SQL 投影行为）；公开项目分支与已监听者排除路径因夹具数据未触发验证；用户自定义字段过滤器未实现。
- 非法过滤器与畸形 `sortBy` 组合的先后优先级可能与上游 ParamsToQueryService 有差异（本批录制避免该组合）；工作区/工作包 available_assignees 的 PrincipalQuery filters/sortBy 未实现。

### 录制与验证

- 脚本 `tools/reference/record_work_packages_available_watchers_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/work_packages_available_watchers_filters_run1/2` 共 109 用例（200 69 + 400 32 + 401 2 + 403 2 + 404 4），两次 110 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_packages_available_watchers_filters.rs`（2 个测试覆盖 109 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2dz. 工作包/项目可指派人员 PrincipalQuery 过滤与排序（第一百三十批）

### 已实现

- `GET /api/v3/work_packages/{id}/available_assignees`、`GET /api/v3/workspaces/{id}/available_assignees` 与 `GET /api/v3/projects/{id}/available_assignees`（项目 identifier 别名路径）补齐 PrincipalQuery 查询参数：
  - `filters`：支持 PrincipalQuery 全部 12 个注册过滤器校验/别名/错误聚合：name、anyNameAttribute、typeahead（标签 Search）、id（HugeList，允许可见主体 ID 与 me，-1/不可见 ID 非法）、type（User/Group/PlaceholderUser/-1）、status（数值 1–5/-1）、member/membership（IntegerListOptional 整数与空白聚合）、accessToAnythingInProject、invitableToMeetingInProject（可见活跃项目 ID + -1）、mentionableOnWorkPackage、internalMentionableOnWorkPackage（单值限制）、mentionableOnMessage；未知过滤器 Rails humanize（customField1→Cf 1）。
  - 复现基础作用域 `possible_assignee` 同列 hash 条件覆盖：member/accessToAnythingInProject/invitableToMeetingInProject/mentionable* 的 `=`/`!` 在 available_assignees 上不改变结果；member `*`/access `*` 保留成员存在条件；member `!*`、access `!*`、invitable `*`/`!*` 在鉴权与校验通过后复现 500；status 混入空白值在通过校验后复现 500。
  - 实际 SQL 生效过滤器：name（按 user_format 拼接名，= / ! / ~ / !~）、anyNameAttribute 与 typeahead（UNACCENT + LIKE，admin 含邮箱字段）、id（me 解析为当前用户）、type、status。
  - `sortBy`：仅 PrincipalQuery NameOrder 的 `name` 升降序合法（按 user_format CASE 排序并追加 id DESC 兜底）；其他键按 Rails 属性显示名报 `Orders ID/Created on/Email/First name/Last name/... does not exist.`；方向校验、重复键末值生效、空数组不回写、对象形式接受、畸形报错。
  - 错误聚合与优先级对齐：先解析 filters 结构再解析 sortBy 结构（畸形优先级 filters→sortBy）；随后按顺序聚合所有过滤器与排序错误（单错误 400 InvalidQuery，多错误 422 MultipleErrors）；所有过滤器均不做静默丢弃校验。权限/可见性/404/403/401 在查询参数解析与校验之前；分页参数与 select 参数忽略。
  - 自链接 `/api/v3/principals?filters=<规范化 filters>[&sortBy=<规范化排序>]`，两端点与 projects/workspaces 别名共用。

### 限制

- 夹具仅管理员存在可指派人员且非空集合仅 1 人（项目 1/2 为 admin，项目 3/4 与 wp38/39 为空）；多用户排序顺序、Group/PlaceholderUser 实际元素、非管理员成功路径与公开项目分支未验证。
- mentionableOnMessage 因夹具 messages/forums 均为空仅覆盖非法值分支；自定义字段（PrincipalQuery 未注册）不在本批范围；`select` 与 `groupBy` 参数按上游忽略/未实现。

### 录制与验证

- 脚本 `tools/reference/record_available_assignees_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/available_assignees_filters_run1/2` 共 192 用例（200 96 + 400 78 + 401 3 + 404 7 + 422 2 + 500 6），两次 193 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/available_assignees_filters.rs`（2 个测试覆盖 192 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ea. Principals 列表 PrincipalQuery 过滤与排序（第一百三十一批）

### 已实现

- `GET /api/v3/principals` 列表接入 PrincipalQuery 查询参数，复用 PrincipalQuery 注册过滤器校验/别名/错误聚合（12 个过滤器同 2dz；`member`/`membership` 规范化键 `membership`）：
  - `filters` 校验与错误聚合：畸形 filters 优先于畸形 sortBy；随后按过滤顺序与排序顺序聚合，单错 400 InvalidQuery、多错 422 MultipleErrors；`mentionableOnWorkPackage` 多值/混合可见性、`internalMentionableOnWorkPackage` 单值限制、`mentionableOnMessage` 夹具空集非法值、`status` 空白混合 500、`member`/`access` `!*` 与 `invitable` `*`/`!*` 运行时 500 等均对齐。
  - 实际 SQL 生效：name（= / ! / ~ / !~，多值 = / ! 用 IN，~ / !~ 取首值）、anyNameAttribute 与 typeahead（admin 含邮箱，非管理员排除邮箱）、id（HugeList 可见主体 ID + me）、type、status（含 -1/NULL 语义）、member（= / ! 按可见活跃项目交集生成 project-level 成员 IN/NOT IN；* 成员存在；!* 500）、accessToAnythingInProject（= / ! 项目任意成员 IN/NOT IN；* 成员存在；!* 500）、invitableToMeetingInProject（= / ! 具 view_meetings 权限成员；*/!* 500）、mentionableOnWorkPackage（= / ! 项目成员或工作包角色 builtin 4/5 成员）、internalMentionableOnWorkPackage（= / ! 项目级具 view_internal_comments 权限成员）。
  - `sortBy` 仅 name 合法（按 user_format CASE 排序并追加 id DESC 兜底），其余键按 Rails 属性显示名报错；方向大小写不敏感、重复键末值生效、空数组不回写、对象形式接受、多排序错误 422 聚合。
  - 列表分页/详情复用既有可见性基础 WHERE（管理员全部、成员可见项目/同组/自身、夹具 outsider 仅自身）；自链接回写规范化 filters（member→membership、空 filters）与 sortBy，分页链接带 filters/sortBy。
  - 保留 available_assignees 语义：`validate_principal_query` 新增 `principal_list_mode` 参数，工作包/项目 available_assignees 传 false 维持同列 hash 覆盖行为，principals 列表传 true 启用实际过滤。

### 限制

- `select` 投影未实现（上游 `select=*` 返回空投影元素集合、`select=total` 返回 `{"total":N}`、`select=id,name` 报 400 列表）；`groupBy` 未实现/忽略。
- 夹具仅 User 主体无 Group/PlaceholderUser，`type=Group/PlaceholderUser` 与 `type!` 仅验证空/全路径；夹具无工作包编辑/评论角色成员与消息，mentionable 的工作包角色分支与 mentionableOnMessage 成功路径未验证；非默认 `user_format` 排序、公开项目与同组可见分支未验证。

### 录制与验证

- 脚本 `tools/reference/record_principals_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/principals_filters_run1/2` 共 254 用例（200 138 + 400 100 + 401 4 + 422 5 + 500 7），两次 255 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/principals_filters.rs`（2 个测试覆盖 254 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2eb. 项目列表 userAction 与阶段门动态过滤器（第一百三十二批）

### 已实现

- 项目列表新增 `userAction`（别名 `user_action`，标签 `User action`）：ListAll 操作符 `=`/`!`/`&=`，按 v18.0.2 AccessControl 的 89 条 Action 元数据（`actions_data::ACTION_ROWS`）校验值（允许 `-1`、空白忽略但保留原始值、重复/未知值 `filter has invalid values.`、非法操作符/空白与值错误按上游顺序聚合），规范化键回写 `userAction`。
- `userAction` SQL 按上游 Capability 默认作用域（member/non_member/non_member_with_anonymous/admin 四分支 UNION）与 Action 元数据构造能力子查询；`=`/`!` 使用单子查询 IN/NOT IN（保留 NOT IN 遇 NULL context 的语义），`&=` 按每个原始值生成独立 IN 子查询以 AND 连接；覆盖多值、空白混入、`-1` 与组合条件。
- 动态阶段门过滤器：`projectStartGate{id}`/`projectFinishGate{id}`（输入别名 `project_start_gate_{id}`、`project_start_gate{id}` 及 camel 形式），仅注册 `project_phase_definitions.start_gate/finish_gate=true` 的定义（夹具 start_gate id 2/3/4，无 finish_gate）；未注册或不存在定义返回 `Filters Project start|finish gate {id} filter does not exist.`；标签 `Project phase gate: {gate_name 小写}`。
- 阶段门条件复用 Date 策略校验 `=d`/`<>d`/`!*`/`t`/`w`；`=d` 取 values 最后值（与阶段过滤取首值不同）、`<>d` 首尾值单端/双端、`!*` 阶段门日期为空；SQL 以 `view_project_phases` 项目权限、`pp.active=true`、定义门标记与门列（start_date/finish_date）构造 EXISTS。
- 项目列表查询参数结构预检对齐：先解析 filters 结构，再校验 sortBy 结构，随后执行过滤器与排序语义校验（语义无效过滤器 + 畸形 sortBy 返回 sortBy malformed 400；语义无效过滤器 + 非法排序键仍先返回过滤器错误）。

### 限制

- 夹具无 finish_gate 定义、无门日期为空的项目阶段、无公开项目/非成员角色能力路径；`userAction` 非管理员非空能力仅成员 project3 空结果；`t`/`w` 门过滤依赖当前日期未持久录制；动态项目自定义字段过滤器（`customFieldN`）仍仅返回不存在文案；`select`/导出未实现。

### 录制与验证

- 脚本 `tools/reference/record_projects_user_action_phase_gates.py`（4 线程并发录制）；录制 `evidence/T04/reference/projects_user_action_phase_gates_run1/2` 共 111 用例（200 69 + 400 38 + 401 4），两次 112 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/projects_user_action_phase_gates.rs`（2 个测试覆盖 111 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ec. OpenAPI/spec 端点（第一百三十三批）

### 已实现

- 新增 `GET /api/v3/openapi.json`、`GET /api/v3/spec.json`（同一 v18.0.2 OpenAPI 3.2.0 静态 JSON 资产，1,340,280 字节）与 `GET /api/v3/spec.yml`（Ruby Psych YAML 静态资产，1,758,913 字节）；支持尾斜杠并忽略查询参数；`servers[0].url` 按 WebConfig 协议/host_name/url_root 动态替换为 `{base_url}/`。
- 认证对齐：JSON 端点匿名返回 Grape 包装错误 `{"error":"<HAL 错误 JSON>"}`（`application/hal+json`，带 Link 头）；无效/过期/锁定/删除/伪造 Token 返回 JSON 包装错误（`application/json`，无 Link 头）并带对应 `www-authenticate`（`invalid_token` 与 `error_description`）；YAML 端点复用标准 HAL 401 响应；未匹配 `/api/v3/openapi` 走既有 404 鉴权回退。
- 缓存与 ETag：成功响应带 `cache-control: max-age=0, private, must-revalidate`、`link: service-desc`、弱 ETag `W/"<sha256 前 32 位>"`；`If-None-Match` 精确匹配返回 304（含 cache-control/etag/link/vary 等，无 CSP 与 content-type），`*` 与不匹配 ETag 返回 200；HEAD 406 未实现（Axum GET 自动 HEAD）。
- Web crate 引入 `sha2`（workspace 既有依赖，同步 Cargo.lock）与 `crates/web/assets/openapi_v3.{json,yml}`；ETag 按响应体字节实时计算以兼容动态 host_name 替换。

### 限制

- 未录制 HEAD（上游 406 空响应）、压缩协商、非默认 host_name/protocol 下 servers URL 替换；OpenAPI 文档内容为 v18.0.2 静态资产，运行期插件/权限扩展不会动态重生成；完整语言目录与 HTTPS 头像 URL 校验仍未覆盖。

### 录制与验证

- 脚本 `tools/reference/record_openapi_spec.py`（4 线程并发录制，保留 etag 头）；录制 `evidence/T04/reference/openapi_spec_run1/2` 共 25 用例（200 10 + 304 2 + 401 12 + 404 1），两次 26 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/openapi_spec.rs`（2 个测试覆盖 25 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ed. 项目/工作区标签列表（第一百三十四批）

### 已实现

- 新增 `GET /api/v3/projects/{id}/labels` 与 `GET /api/v3/workspaces/{id}/labels`（数字 ID、identifier 与尾斜杠；自链接统一回写 `/api/v3/workspaces/{project_id}/labels`），复用 LabelQuery 的 name 过滤校验、错误聚合、排序拒绝（当前 LabelQuery 无合法排序键）、运行时空值 500 与分页/select 忽略语义。
- 权限对齐 `authorize_in_any_work_package(:view_work_packages, in_project: project)`：项目不可见/不存在/非法或 0 ID 返回 404；可见但无 `view_work_packages` 权限返回 403；复用 `user_has_work_package_permission_in_project` 覆盖项目成员与工作包分享成员（share 用户通过 WorkPackage 38 的 Work package viewer 角色在项目 3 返回 200）；匿名/过期 401。
- 排序按 `Label.ordered_by_relevance_for(project)`：先当前项目已使用（EXISTS labelings→work_packages.project_id）DESC，再全局使用次数 DESC，再 LOWER(name) ASC；项目 1 顺序 [Website, Marketing, Speakers, UX, Security]，项目 2–4 顺序 [Website, Marketing, UX, Security, Speakers]；name 过滤后保持 relevance 排序与分页计数。
- 仓储新增 `list_project_labels_page(project_id, name_filter, limit, offset)`，Web 复用 labels 集合 HAL 渲染与 `/api/v3/workspaces/{id}/labels?filters=...&offset=...&pageSize=...` 链接生成。

### 限制

- 排序键全部被 LabelQuery 拒绝（仅验证错误路径）；`select` 投影忽略；夹具仅 5 个标签且项目 3/4 无 labelings（仅覆盖未使用回退排序）；未构造可见但缺 `view_work_packages` 权限的项目样本；标签写操作未实现。

### 录制与验证

- 脚本 `tools/reference/record_workspace_labels.py`（4 线程并发录制）；录制 `evidence/T04/reference/workspace_labels_run1/2` 共 73 用例（200 34 + 400 21 + 401 4 + 404 10 + 422 3 + 500 1），两次 74 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/workspace_labels.rs`（2 个测试覆盖 73 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ee. Capabilities 列表与详情（第一百三十五批）

### 已实现

- 新增 `GET /api/v3/capabilities`（SqlIndex）：复用 v18.0.2 的 89 条 Action 元数据与 Capability 四分支 UNION 能力计算 SQL，应用 CapabilityQuery 可见范围（管理员全上下文；非管理员 `context_id IS NULL` 或 `Project.visible`；principal 为可见且 not_builtin/not_locked 主体）与固定排序 action ASC / principal_id ASC / context_id ASC。
- 过滤器：PrincipalId（别名 `principal`/`principalId`/`principal_id`，Integer 策略 `=`/`!`/`>=`/`<=`/`*`/`!*`，空白/非整数/操作符错误）、Context（`g`/`wN`/`pN` 解析、`=`/`!`、malformed value）、Action（`[a-z_]+/[a-z_]+`、`=`/`!`）、Id（`action/[gwp]N-principal`、`=`/`!`）；最小过滤器校验（principal/context/id 任一 `=`，否则追加 `Filters need to include at least one filter for principal, context or id with the '=' operator.`），错误按 filters→orders→minimum 顺序聚合，单错 400 / 多错 422；规范化键回写 principal/context/action/id。
- 排序仅接受 `id`（非法方向文案使用 Action 标签），但结果顺序始终由 CapabilityQuery 重写为 action/principal/context；sortBy 结构畸形优先于语义过滤器校验。
- 分页复用 list window（pageSize -1 截断 1000、pageSize 0 仍输出 nextByOffset 条件）；SQL 集合链接固定回写 `filters=...&offset=...&pageSize=...&select=...(&sortBy=...)`，链接顺序 self/jumpTo/changeSize/nextByOffset/previousByOffset，响应体采用 PostgreSQL JSON 空格格式（`: ` 与 `, `）。
- `select` 支持默认（`*,elements/*`）、`*`（无 `_embedded`）、`total`（仅 `{"total": N}`）、`elements/id`（仅 `_embedded.elements` 的 id 投影）。
- 实现 `GET /api/v3/capabilities/{*id}` 详情（通配路由支持未编码斜杠与 `%2F` 编码）：按 id 解析+可见性查询命中返回单元素 HAL，不存在/无权限/格式非法返回 404；`contexts/global` 静态路由保持优先。
- 仓储新增 `list_capabilities_page`（可见性 + 过滤条件 + 左连接 projects/users 取上下文/主体标题与类型）；应用新增 CapabilityRecord/CapabilityView/CapabilitySelect/CapabilityFilterCondition 及解析校验；Web 新增 capabilities 列表/详情 HAL 与 spaced JSON 输出。

### 限制

- `select` 仅支持上述四种投影，其余 SQL select 树组合未实现；`sortBy` 除 id 外键进入错误路径；夹具主体均为 User 且上下文均为 project，Group/PlaceholderUser 链接与 program/portfolio 上下文链接未验证；能力计算仍基于 v18.0.2 静态 89 条 Action 元数据。

### 录制与验证

- 脚本 `tools/reference/record_capabilities.py`（4 线程并发录制）；录制 `evidence/T04/reference/capabilities_run1/2` 共 82 用例（200 44 + 400 22 + 401 5 + 404 3 + 422 8），两次 83 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/capabilities.rs`（2 个测试覆盖 82 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ef. 项目查询子端点别名与 Render POST 端点（第一百三十六批）

### 已实现

- 新增 `GET /api/v3/projects/{id}/queries/default`、`/queries/schema`、`/queries/filter_instance_schemas`（数字 ID、identifier 与尾斜杠；复用工作区同名 handler，自链接与响应内容与 `/workspaces/{id}/...` 一致）；补齐工作区同名端点的尾斜杠路由。
- `queries/default` 自链接追加 `query_id` 参数（按既有参数排序 filters/groupBy/includeSubprojects/offset/pageSize/query_id/showHierarchies/showSums/sortBy 排序）；过滤/列/排序嵌入与分页参数保持既有逻辑。
- 新增 `POST /api/v3/render/{format}` 与尾斜杠路由：鉴权优先（匿名/过期 401），再按 content-type 判定：缺失且无请求体返回 406 text/plain `Missing content-type header`；缺失但有请求体按 Rack 默认 `application/x-www-form-urlencoded` 走 415；`application/json`/`application/hal+json`/`text/plain`（含 charset）返回 410 Gone 体 `410`（cache-control no-cache、Link service-desc）；其他 content-type 返回 415 TypeNotSupported 文案；同路径 GET 走 fallback 404 鉴权回退。
- 兼容测试模板扩展支持 GET/POST 与 `request_body` 字段回放。

### 限制

- Render 端点对 `application/vnd.api+json`/`text/html` 等类型上游返回的纯文本 415 变体未实现（统一按 TypeNotSupported JSON 文案；已录制 application/octet-stream 415）；render 端点不解析请求体内容（固定 410）。`query_id` 仅回写自链接，上游默认查询同样不按指定 id 取查询内容。非默认语言/url_root 下自链接未录制。

### 录制与验证

- 脚本 `tools/reference/record_project_query_aliases_render.py`（4 线程并发录制，支持 POST 请求体）；录制 `evidence/T04/reference/project_query_aliases_render_run1/2` 共 52 用例（200 21 + 401 9 + 404 10 + 406 1 + 410 9 + 415 2），两次 53 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/project_query_aliases_render.rs`（2 个测试覆盖 52 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2eg. 成员关系非管理员与共享工作包成员可见性（第一百三十七批）

### 已实现

- `member_visibility_clause` 对齐 v18.0.2 `Members::Scopes::Visible`：项目成员分支要求 `view_members` 且 `entity_type IS NULL AND entity_id IS NULL`；新增 `view_shared_work_packages` + `m.entity_type = 'WorkPackage'` + `WorkPackage.visible` 的共享工作包成员分支（复用 `project_permission_visibility_clause` 与 `work_package_visible_exists`）。
- `find_visible_membership` 移除仅管理员可查看实体成员的 `entity_guard`，使具备 `view_shared_work_packages` 且可见目标工作包的非管理员（夹具 member）可读取共享成员详情（id 5，无 update/updateImmediately 链接）；无权限/不可见/不存在/非法 ID 维持 404，管理员 id 1/5 保持 200。
- 成员详情路由补齐尾斜杠 `/api/v3/memberships/{id}/`（与上游一致 200）；成员列表仍按上游 API 排除实体成员（非管理员总数为 0），过滤/排序/分页/400/401 与既有逻辑保持一致。

### 限制

- 夹具无具备 `view_members` 的非管理员项目角色样本，非管理员项目成员分支成功路径仅按 SQL 实现未录制；`shared_work_package_members` 仅验证单个 WorkPackage 共享（id 5），继承角色/多角色、其他实体类型（如 Meeting/Project/Portfolio）共享、公开项目内非成员分支与 Group/PlaceholderUser 主体未验证。
- 成员列表的非管理员 `entityType=WorkPackage` 等过滤器按上游仍固定返回 0（列表接口排除实体成员行）；`select` 投影未实现。

### 录制与验证

- 脚本 `tools/reference/record_memberships_visibility.py`（4 线程并发录制）；录制 `evidence/T04/reference/memberships_visibility_run1/2` 共 39 用例（200 18 + 400 2 + 401 6 + 404 13），两次 40 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/memberships_visibility.rs`（2 个测试覆盖 39 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2eh. 工作区集合别名与项目/工作区尾斜杠（第一百三十八批）

### 已实现

- 新增 `GET /api/v3/workspaces` 与 `/api/v3/workspaces/` 别名，复用 `projects_list_get`（响应与 `/api/v3/projects` 一致，自链接仍为 `/api/v3/projects?...`）；补齐 `GET /api/v3/projects/` 集合尾斜杠。
- 补齐 `GET /api/v3/workspaces/{id}/`、`/api/v3/projects/{id}/` 详情尾斜杠，以及项目/工作区下 work_packages、available_assignees、types、categories、versions 别名尾斜杠（labels 尾斜杠复用既有路由）。
- 导出扩展别名补齐 `/api/v3/workspaces.{csv,xls,pdf,atom}`（与 `/api/v3/projects.*` 一致返回标准 HAL JSON）；`.json`/`.xml` 格式后缀未纳入本批（`.json` 上游 content-type 为 application/json）。
- 本批同时确认 `/api/v3/workspaces` 的过滤（active/id/name/public/templated）、排序（name/id/projectStatus）、分页、错误聚合与鉴权/过期/无效 Token 行为与 `/api/v3/projects` 一致。

### 限制

- `.json`/`.xml` 等格式后缀与非默认 url_root 未覆盖；工作区写操作（PATCH/DELETE/update_form）仍属后续批次。
- OpenAPI GET 路由中 `GET /api/v3/work_packages/{id}/pdf` 仍未实现（依赖 PDF 渲染与当前时间，未纳入本批）。

### 录制与验证

- 脚本 `tools/reference/record_workspaces_collection.py`（4 线程并发录制）；录制 `evidence/T04/reference/workspaces_collection_run1/2` 共 64 用例（200 45 + 400 5 + 401 8 + 404 6），两次 65 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/workspaces_collection.rs`（2 个测试覆盖 64 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ei. 查询详情 GET 查询串参数覆盖（第一百三十九批）

### 已实现

- `GET /api/v3/queries/{id}` 支持查询串覆盖并写回规范自链接（`valid_subset` 消费后从自链接省略，`validSubset` 等未知参数保留排序编码）：`offset`/`pageSize`（非法值归一为 1/0，1-based 页偏移）、`filters`（支持 status/type/assignee/targetVersion/parent/manualSort 及别名，替换查询过滤，JSON 解析错误与未知过滤文案对齐；结果过滤/可见性执行）、`sortBy`（id/status 等列映射与非法列文案）、`columns[]`（别名与非法列 400，非括号 JSON 500）、`highlightedAttributes[]`（非法高亮 400，高亮模式非 inline 时结果链接省略高亮属性）、`showSums`（全结果集合合计与 sumsSchema 链接）、`showHierarchies`、`includeSubprojects`、`timelineVisible`、`highlightingMode`、`timelineZoomLevel`。
- 查询详情结果集合支持真实总计数、1-based 分页切片、`previousByOffset`/`nextByOffset` 链接（含 pageSize=0 时 next 判定）、分页/过滤/排序/列/高亮/显示标志同步写入顶层 `results` 链接（顶层分页保留原始请求参数、结果集合使用归一值）与结果 `_links`，并保留结果 schemas/representations。
- 查询详情结果执行移除仅项目查询限制，使全局查询在覆盖过滤后可按可见性执行（原 templated parent 过滤仍返回 0）；查询列表/视图嵌入调用保持默认 20 条、offset 1 行为。

### 限制

- `groupBy` 覆盖（分组结果顺序与分组计数/合计）、`displayRepresentation`、`timestamps`、`timelineLabels` 与 `select` 投影未实现；`filters` 覆盖仅支持详情既有 6 类查询过滤键及 `=`/`o` 等既有执行语义，其他查询过滤器/多列排序组合未验证；全局查询覆盖过滤仅按首个排序键执行，未验证完整多列排序。`valid_subset` 仅消费参数不改变自链接，未实现忽略无效查询子集的语义。

### 录制与验证

- 脚本 `tools/reference/record_query_detail_params.py`（4 线程并发录制）；录制 `evidence/T04/reference/query_detail_params_run1/2` 共 50 用例（200 36 + 400 6 + 401 3 + 404 4 + 500 1），两次 51 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/query_detail_params.rs`（2 个测试覆盖 50 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ej. 查询默认端点 GET 查询串参数覆盖（第一百四十批）

### 已实现

- `GET /api/v3/queries/default`、`/api/v3/workspaces/{id}/queries/default`、`/api/v3/projects/{id}/queries/default`（含尾斜杠）解析查询串并写回规范自链接（`valid_subset` 消费后省略，`validSubset` 等保留排序编码）：复用集合参数校验支持 `columns[]`/`c[]`/`column_names[]`（别名、非法列 400、非括号 JSON 500）、`highlightedAttributes[]`（非法高亮 400）、`groupBy`（分组集合/`embedded.groupBy`/`links.groupBy`，非法分组 400，空 `groupBy=` 关闭层级）、`filters`/`sortBy`/`pageSize`/`offset`/`showSums`/`showHierarchies`/`includeSubprojects`、`timelineVisible`、`timelineZoomLevel`、`highlightingMode`、`valid_subset`。
- 查询默认顶层列/高亮列随覆盖参数输出；显示标志与高亮模式写入响应；`valid_subset=true` 归一过滤空值并按默认高亮列填充结果链接；集合结果链接同步 `columns[]`/`highlightedAttributes[]`/`groupBy`/`highlightingMode`/分页/总数/分组/合计/层级，`highlightingMode` 非 inline 时省略 `highlightedAttributes[]`（参数顺序 filters→groupBy→highlightedAttributes→highlightingMode）。
- 集合视图新增 `highlighting_mode_param`，默认查询 HAL 补齐 `_embedded.groupBy` 与 `_links.groupBy`；工作区/项目别名自链接保持 workspace 形式。

### 限制

- `timelineLabels`、`displayRepresentation`、`timestamps` 多值、`select` 投影与未知列/分组组合未实现；查询默认 `valid_subset` 仅实现空值清理与默认高亮列填充，未覆盖无效列/排序剔除语义；非默认 url_root 下自链接未录制。

### 录制与验证

- 脚本 `tools/reference/record_query_defaults_params.py`（4 线程并发录制）；录制 `evidence/T04/reference/query_defaults_params_run1/2` 共 52 用例（200 39 + 400 4 + 401 4 + 403 1 + 404 3 + 500 1），两次 53 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/query_defaults_params.rs`（2 个测试覆盖 52 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ek. 查询详情 groupBy 分组覆盖（第一百四十一批）

### 已实现

- `GET /api/v3/queries/{id}` 查询串新增 `groupBy` 覆盖（支持 status/assignee/assigned_to/priority/type/project/author/responsible/category/done_ratio/target_versions/observed_in_versions/labels 规范化，非法分组 400 `Can't group by: ...`，空 `groupBy=` 清除分组并关闭层级，`showHierarchies=true` 与分组互斥 400）。
- 分组结果通过 `work_package_group_aggregates` 按全结果集计算分组计数/顺序/值/链接（status/priority/type/project/category/users/done_ratio 等），`showSums=true` 时输出分组 sums 与 totalSums；分组排序与结果元素顺序同步 store `group_by` 排序（支持分页切片/offset/nextByOffset）。
- HAL 分组结构：`value` 可为 null、`valueLink[].href` 可为 null、分组 `sums`、`_links.groupBy` 使用 v3 分组 id，而结果链接 `groupBy` 保留规范化 AR 参数名（如 assigned_to/done_ratio）；查询详情 `_embedded.groupBy` 元数据与链接同步更新。

### 限制

- `target_versions`/`observed_in_versions`/`labels` 多值分组的全部 valueLink 未完整实现（仅回退单一/空链接，未录制）；分组 `showSums` 仅覆盖聚合工时/故事点/完成率与零值成本，真实成本聚合未实现；`displayRepresentation`/`timestamps`/`timelineLabels`/`select` 投影仍未实现；分组与跨组多列排序组合未验证。

### 录制与验证

- 脚本 `tools/reference/record_query_detail_group_by.py`（4 线程并发录制）；录制 `evidence/T04/reference/query_detail_group_by_run1/2` 共 30 用例（200 23 + 400 3 + 401 2 + 404 2），两次 31 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/query_detail_group_by.rs`（2 个测试覆盖 30 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2el. 查询详情多值与用户/分类分组补全（第一百四十二批）

### 已实现

- 查询详情 `groupBy` 补全 `target_versions`/`observed_in_versions`/`labels` 多值分组：按全结果集聚合值生成排序后的逗号分隔名称、按名称排序的多个 `valueLink`（带 `title`）或空链接、`null` 分组空 `valueLink` 且排在末尾；同时支持空值标量分组（`done_ratio`/`responsible`/`category`）单条 `href: null` 链接。
- 补全 `author`/`responsible`/`category`/`percentageDone` 等分组名称/链接/排序；分组查询支持 `showSums`、`filters`、`sortBy`、`columns[]`、`highlightingMode`、`valid_subset` 与分页组合。
- 新增 `GET /api/v3/queries/{id}/` 尾斜杠路由（与上游 200 对齐）。

### 限制

- 分组 `showSums` 仍仅聚合工时/故事点/完成率与零值成本，真实成本聚合未实现；`displayRepresentation`/`timestamps`/`timelineLabels`/`select` 投影与跨组多列排序组合未验证；多值分组仅验证`labels`非空与版本全空夹具，非空版本多值组合未在夹具出现。

### 录制与验证

- 脚本 `tools/reference/record_query_detail_group_by_multi.py`（4 线程并发录制）；录制 `evidence/T04/reference/query_detail_group_by_multi_run1/2` 共 26 用例（200 24 + 400 2），两次 27 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/query_detail_group_by_multi.rs`（2 个测试覆盖 26 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2em. 查询显示表示、时间线标签与时间戳（第一百四十三批）

### 已实现

- 查询详情与默认端点（含工作区/项目别名）支持 `displayRepresentation`（非空输出、空值省略）、`timelineLabels`（保留请求键顺序的 JSON 输出；键集必须恰为 left/right/farRight，否则 400 `Timeline labels is invalid.`；`{}` 允许；空/非法 JSON 文案对齐），使用 `RawValue` 保持键顺序。
- `timestamps` 支持 `now`→`PT0S`、ISO 持续时间列表、空值与重复值；响应 timestamps 列表与历史标记（非单 `PT0S`）同步到结果链接末尾 `timestamps` 参数；非法值 400 `The string "..." cannot be parsed to a Timestamp.`。
- `timelineZoomLevel` 非法值返回 500（对齐上游），有效值 days/weeks/months/quarters/years/auto；结果链接与客户端参数保持一致。

### 限制

- 绝对时间戳/相对关键词的历史工作包属性与时间旅行求值未实现（仅解析 PT0S/now/持续时间并回显响应与结果链接参数）；`timelineLabels` 值嵌套对象顺序/转义极端情况与本地化未验证；`select` 投影与数据库既有非空 display_representation 存储字段未纳入。

### 录制与验证

- 脚本 `tools/reference/record_query_display_timeline.py`（4 线程并发录制）；录制 `evidence/T04/reference/query_display_timeline_run1/2` 共 43 用例（200 28 + 400 13 + 500 2），两次 44 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/query_display_timeline.rs`（2 个测试覆盖 43 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2en. 工作包子项目/仅子项目/项目阶段过滤器（第一百四十四批）

### 已实现

- 工作包集合 `WorkPackageQuery` 补齐 `subproject_id`/`subprojectId`（Including subproject）、`only_subproject_id`/`onlySubprojectId`（Only subproject）与 `projectPhaseDefinition`/`project_phase_definition_id`（Project phase）过滤器校验、规范化键回写（`subprojectId`/`onlySubprojectId`/`projectPhaseDefinition`）及错误聚合文案。
- 仓储新增 `list_visible_subproject_ids`（按项目 lft/rgt 后代、active/公开/成员可见性），store 执行子项目 Any/None/Equals/NotEquals、仅子项目 `=`/`!` 集合（空集合返回 0）与工作包 `project_phase_definition_id` 的 `=`/`!`/`*`/`!*` 条件；项目阶段值按 `view_project_phases` 权限与阶段定义列表校验。
- 全局无项目上下文 `subproject_id=*`/`!*` 复现上游 500，值校验/空值/非法操作符/重复值错误与工作区成员路径对齐。

### 限制

- 夹具 4 个项目均为根项目（无嵌套后代），子项目 `=`/`!` 与 `only_subproject_id` 成功分支仅按 SQL 实现未持久录制；工作包 `project_phase_definition_id` 夹具全为空，仅验证 `*`/`!*`/`!`/错误路径；项目阶段过滤器的活跃阶段 join 与权限裁剪未按非空阶段关联数据验证。

### 录制与验证

- 脚本 `tools/reference/record_work_package_subproject_phase_filters.py`（4 线程并发录制）；录制 `evidence/T04/reference/work_package_subproject_phase_filters_run1/2` 共 48 用例（200 21 + 400 25 + 500 2），两次 49 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_subproject_phase_filters.rs`（2 个测试覆盖 48 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2eo. 项目版本集合查询参数（第一百四十五批）

### 已实现

- 项目/工作区版本集合（`GET /api/v3/projects/{id}/versions` 与 `/workspaces/{id}/versions`，含 identifier 路径）接入上游 `ParamsToQuery` 流程：支持 `filters`（name 字符串 `=`/`~`/`!`/`!~`、status/sharing 列表 `=`/`!` 与 `-1` 特殊值、允许值校验与空白/重复/非法值错误文案）、`sortBy`（id/name 升序降序，含对象/键值对数组、大小写别名，未知键/非法方向文案）与 `groupBy`（`Group bys {name} does not exist.`）；过滤器值支持上游 Array 语义（字符串/数字/缺省/null 归一化），同一过滤键后值覆盖前值。
- 校验按 filters → orders → groupBy 聚合为 `ApiError::multiple_errors`（单错误 400 InvalidQuery，多错误 422 MultipleErrors 且 `_embedded.errors` 顺序一致）；结构畸形（filters/sortBy JSON 解析失败）优先于校验错误返回 400。
- 自链接按 Rails `params.except("id").to_query` 规则回写原始查询参数：排除 `id`、键名排序、`+` 空格与 `%XX` 编码、保留未知参数（如 foo/offset/pageSize 不参与执行但进入自链接）；项目 identifier 路径自链接固定为数字 workspace id。
- 仓储新增 `list_project_shared_versions_filtered`：在既有共享版本范围 SQL（项目自有/system/tree/ancestors/descendants/hierarchy 递归）上叠加版本过滤器条件与 `id`/`name` 排序（默认/无 id 排序追加 `id DESC`）；仓储 trait 提供默认转发实现，旧 `list_project_shared_versions` 复用新方法。

### 限制

- 夹具项目 2 仅有 3 条 `sharing=none`/`status=open` 版本，非 none 共享范围（system/tree/hierarchy/descendants）与 locked/closed 状态分支仅在既有 SQL 中保留，未新增持久数据验证；非管理员仅有项目 3 空版本成功路径（member 200 空集合），非空项目 2 仅管理员可见；多键 filter 对象仅验证首键（serde_json 键排序未保留原始插入顺序），重复查询键仅取末值，嵌套 `filters[]` 形式未纳入。

### 录制与验证

- 脚本 `tools/reference/record_project_versions_query.py`（4 线程并发录制）；录制 `evidence/T04/reference/project_versions_query_run1/2` 共 80 用例（200 44 + 400 29 + 422 6 + 401 1），两次 81 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/project_versions_query.rs`（2 个测试覆盖 80 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ep. 非工作包日志活动详情兼容（第一百四十六批）

### 已实现

- `GET /api/v3/activities/{id}` 对非 WorkPackage 日志（Project/News/WikiPage/Meeting/Attachment）对齐上游实际行为：日志存在且 journable 所属项目对查看者可见时返回 500 InternalServerError（上游 ActivityRepresenter 对非 WorkPackage journable 抛错），项目不可见或日志不存在/非数字/越界/meeting_cause 返回 404 NotFound，匿名 401；WorkPackage 日志沿用既有 200/404 与可见性/meeting cause 逻辑。
- 仓储新增 `find_non_work_package_activity_journal`：按日志类型解析所属项目（Project 直接 project_id；News/WikiPage/Meeting 查对应表；Attachment 从 Grids::Grid 容器解析），应用层复用 `visible_project_detail_record` 判断项目可见性（含成员/共享工作包所在项目与管理员），trait 提供默认返回 None 以兼容 mock。

### 限制

- 上游非 WorkPackage 日志的 500 为表示器抛错路径（comment/workPackage 链接假定 WorkPackage journable），本批仅复现状态码与错误体，未实现非 WorkPackage 活动表示；News/Wiki/Meeting/Attachment 日志夹具均属项目 1/2（仅管理员可见），非管理员可见非 Project 类型日志的 500/权限分支未验证；Attachment 仅支持 Grids::Grid 容器，其他容器类型返回 404。

### 录制与验证

- 脚本 `tools/reference/record_activity_non_work_package.py`（4 线程并发录制）；录制 `evidence/T04/reference/activity_non_work_package_run1/2` 共 81 用例（404 59 + 500 20 + 200 1 + 401 1），两次 82 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/activity_non_work_package.rs`（2 个测试覆盖 81 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2eq. 工作包集合 valid_subset 规范化（第一百四十七批）

### 已实现

- 工作包集合（全局/项目/工作区/identifier，经 `work_package_collection_view`）支持 `valid_subset` 存在且非空（含 false/1，空白等同未提供）时执行子集规范化：无效 `columns[]` 丢弃（全无效回落默认列，自链接省略 columns）、无效 `highlightedAttributes[]` 丢弃（全无效省略；未提供时补默认 status/priority/dueDate，高亮模式非 inline 时链接省略）、无效 sortBy 列剔除（全部剔除后 sort_criteria 为空且自链接省略 sortBy，结果按 id 降序）、无效 groupBy 丢弃（保留 showHierarchies 默认 false 行为）。
- 过滤器在 valid_subset 下：未知过滤键移除；status `=`/`!` 清理为合法状态 ID（无效/空白/非数字剔除，清空则移除过滤），无值前缀状态操作符清理 values 为空保留；subject/description 清理空白值并在无有效值/非法操作符时移除；默认状态过滤 values 在 valid_subset 下序列化为 `[]`；有效过滤器保持顺序与值清理结果。
- 关联候选端点 `GET /api/v3/work_packages/{id}/available_relation_candidates` 在 valid_subset 非空时复现上游 500（空白时正常 200）；保留 `highlightingMode` 非法 400（`Highlight mode is not set to one of the allowed values.`）、`timelineZoomLevel` 非法 500、timestamps 非法 400；补充 subject/description 空白基线 400（`Subject/Description can't be blank.`）。

### 限制

- valid_subset 的过滤器清理仅覆盖 status、subject、description 与未知键丢弃；其他已支持过滤器在 valid_subset 下若非法仍按普通错误返回（未逐项实现上游 valid_values! 部分清理）；sortBy 已补齐 22 个属性列与模块校验（见 2ev）；groupBy 有效键保持既有子集。
- 关联候选 valid_subset 为何上游 500 未深究（仅复现状态码）；timelineZoomLevel 有效值不写入集合自链接（与上游一致）；未覆盖公开项目/非管理员组合与自定义字段列（夹具无自定义字段）。

### 录制与验证

- 脚本 `tools/reference/record_wp_collection_valid_subset.py`（4 线程并发录制）；录制 `evidence/T04/reference/wpc_valid_subset_run1/2` 共 58 用例（200 40 + 400 14 + 500 4），两次 59 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/work_package_collection_valid_subset.rs`（2 个测试覆盖 58 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2er. 全局版本集合查询参数一致性（第一百四十八批）

### 已实现

- 全局 `/api/v3/versions` 与项目版本端点共用 `parse_version_collection_query`：结构解析（filters 值字符串/数字/null/缺省按 Array 语义归一化；缺失/非字符串操作符按非法操作符；多键对象取首键；重复过滤键后值覆盖）；filters/orders/groupBy 校验错误按顺序聚合（单错误 400、多错误 422 MultipleErrors），结构畸形（filters/sortBy JSON）先于校验错误；groupBy 任意值（含空串/createdAt）返回 `Group bys {name} does not exist.`。
- 全局列表 HTTP 查询参数新增捕获 `groupBy`（ListQueryParams group_by），自链接沿用规范化 query 参数序列化（filters JSON 规范化为数组/转换后的字符串值、sortBy 规范化为 `[["col","dir"]]` 对、空 filters `[]`、忽略未知参数与分页参数），groupBy 错误路径与上游一致。
- 项目版本解析复用同一核心并保持原始查询串自链接回写（第一百四十五批行为不变）。

### 限制

- 与全局版本既有相同夹具限制（3 个版本均 open/none、描述为空）；排序仍限 id/name；多键过滤对象依赖 serde_json 键顺序（排序后取首键），重复查询键按末值解析；非字符串 operator 等极端结构未记录。

### 录制与验证

- 脚本 `tools/reference/record_versions_query_parity.py`（4 线程并发录制）；录制 `evidence/T04/reference/versions_query_parity_run1/2` 共 42 用例（200 16 + 400 20 + 422 6），两次 43 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/versions_query_parity.rs`（2 个测试覆盖 42 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2es. 查询详情/默认 valid_subset 与 Grape 布尔解析（第一百四十九批）

### 已实现

- Grape Boolean 语义解析 `valid_subset`：true/1/yes/TRUE（忽略大小写）→ true，false/0/no/空 → false，非法值 → 400 BadRequest `Bad request: valid_subset is invalid`；查询默认端点（`/queries/default` 与 workspace/project 别名）改用该解析。
- 查询详情 `GET /api/v3/queries/{id}` 支持 valid_subset：无效 `columns[]` 丢弃（全无效回落默认列，全局查询默认列末尾包含 project）、无效 `highlightedAttributes[]` 丢弃（全无效时顶层/嵌入高亮回退默认 status/priority/dueDate，但结果自链接省略 highlightedAttributes；有效高亮保留）、无效 filters 键丢弃（全无效时清空过滤器覆盖既有查询过滤）、无效 sortBy 列丢弃（全无效时 sort_criteria 为空、响应 sortBy 为空）、无效 groupBy 丢弃（清空既有分组并沿用 showHierarchies 默认 false；显式 showHierarchies=true 时保留 true）。
- 查询默认端点通过集合构建器获得同等列/高亮/过滤/排序/分组清理；修复分组查询空结果输出 `groups: []` 与查询详情结果自链接高亮省略标记。

### 限制

- 查询详情/默认 valid_subset 的过滤器/排序清理仅覆盖既有已支持子集（未知键/未知列丢弃）；已知过滤器的 valid_values! 部分清理、完整可排序列与多列结果排序仍限现有实现（全局查询多列排序未实现，相关用例通过显式 sortBy 控制顺序）；非字符串 operator 等极端结构未记录；项目查询仅用 query 3 验证。

### 录制与验证

- 脚本 `tools/reference/record_query_valid_subset.py`（4 线程并发录制）；录制 `evidence/T04/reference/query_valid_subset_run1/2` 共 52 用例（200 41 + 400 11），两次 53 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/query_valid_subset.rs`（2 个测试覆盖 52 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2et. 查询详情多列排序与 sprint/position 模块校验（第一百五十批）

### 已实现

- 查询详情结果执行改为应用全部 sort_by 条件（不再仅首列），支持 id/status/sprint/position/manualSorting 映射；无 id 条件时默认追加 id desc 决胜（Query::SortCriteria criteria_with_default_order），manualSorting 保留既有同向 id 决胜；store 排序循环上限扩至 4 以容纳 3 列用户排序 + id 决胜，新增 wp.sprint_id / wp.position 排序 SQL。
- 修复 status 排序方向决胜：status 任意方向后均追加 id desc（此前 desc 时错误使用 id asc）；单列 status/id 排序行为与既有录制保持一致。
- 查询详情 sortBy 校验增加项目上下文可排序列：显式 sprint/position 仅当查询无项目（全局查询）或所属项目启用 backlogs 模块时有效；否则 400 `Can't sort by column: sprint|position`（valid_subset 下剔除该排序条件）；query3（project1 无 backlogs 拒绝）与 query17（project2 有 backlogs 探测 200）。

### 限制

- 结果执行排序仅映射 id/status/sprint/position/manualSorting；subject/priority/type/assignee/日期/自定义字段等其余列仍回退为 id 排序（可接受参数与响应 sortBy 但结果顺序未完整实现）；分组 + 多列排序组合未新增验证；sprint 排序在夹具全 null 值下无差异；project2 带 backlogs 的显式 position/sprint 成功路径未持久录制（仅探测确认 200）。

### 录制与验证

- 脚本 `tools/reference/record_query_detail_multi_sort.py`（4 线程并发录制）；录制 `evidence/T04/reference/query_detail_multi_sort_run1/2` 共 18 用例（200 14 + 400 4），两次 19 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/query_detail_multi_sort.rs`（2 个测试覆盖 18 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2eu. 查询详情属性列结果排序补全（第一百五十一批）

### 已实现

- 查询详情结果排序扩展至 24 个属性/分组列：subject、type、priority、assignee、author、responsible、category、project、startDate、dueDate、percentageDone、estimatedTime、remainingTime、createdAt、updatedAt、duration、storyPoints、targetVersions、observedInVersions、labels（连同既有 id/status/sprint/position/manualSorting）。`query_v3_column_to_ar` 与 `query_column_from_ar`/`query_metadata` 补齐 author/targetVersions/observedInVersions/labels/createdAt/updatedAt/estimatedTime/remainingTime 映射与标题（Created on/Updated on/Work/Remaining work）。
- store 排序 SQL 对齐上游：type/priority 使用 position 子查询；project/category 与用户列（lastname/firstname/id）按 LOWER 文本 + id 多表达式；日期/工时/完成率/进度/创建更新时间直接列；版本与标签按 STRING_AGG 子查询；方向由显式 asc/desc 控制，默认 id desc 决胜保持不变。
- storyPoints 与 sprint/position 同属 backlogs 模块可用列：项目查询未启用 backlogs 时返回 400 `Can't sort by column: story_points`（valid_subset 下剔除），全局查询可用。

### 限制

- 分组与多列排序组合仍未验证；remainingTime 使用 remaining_hours 列，派生剩余工时未纳入；project/category 大小写使用 LOWER 与上游一致但排序 collation 由数据库决定；其余列排序在 query3 项目验证，project/position/sprint/versions/labels 在 query2 全局验证；自定义字段与派生/汇总列排序未实现。

### 录制与验证

- 脚本 `tools/reference/record_query_detail_sort_columns.py`（4 线程并发录制）；录制 `evidence/T04/reference/query_detail_sort_columns_run1/2` 共 44 用例（200 42 + 400 2），两次 45 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/query_detail_sort_columns.rs`（2 个测试覆盖 44 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ev. 工作包集合/查询默认 sortBy 属性列补全（第一百五十二批）

### 已实现

- 工作包集合（全局、项目/工作区、query default 通过共享构建器）`sortBy` 支持全部 22 个属性列（subject/type/priority/assignee/author/responsible/category/project/startDate/dueDate/percentageDone/estimatedTime/remainingTime/createdAt/updatedAt/duration/storyPoints/targetVersions/observedInVersions/labels/position/sprint）及别名（assignedTo、start_date、doneRatio 等），回写规范 v3 名称（如 assignee/percentageDone）；`v3_sort_column` 补齐映射。
- 解析对齐：空数组 `sortBy=[]` 保持默认 `id asc`；未知列、混合非法列 400 `Can't sort by column: ...`；非法方向归一为 asc；malformed JSON 使用 JSON gem 文案（`unexpected character: 'abc' at line 1 column 1`）；valid_subset 下未知/模块受限列剔除；storyPoints/sprint/position 受项目 backlogs 模块限制（项目1/3 400，项目2 200，全局 200；错误文案使用 AR 列名如 story_points）。
- store 排序在无 id 条件时默认追加 `wp.id DESC` 决胜（manualSorting 追加同向 wp.id）；单列/关联/属性排序结果顺序对齐上游。

### 限制

- 分组与多列排序组合、超过 3 列排序截断、别名之外的 WpPropertyNameConverter 边界（大小写/typeId 等）未验证；关联候选端点排序受同一 store 逻辑影响但未新增录制；project2 backlogs 三列仅录制 asc 单列。

### 录制与验证

- 脚本 `tools/reference/record_wp_collection_sort_columns.py`（4 线程并发录制）；录制 `evidence/T04/reference/wp_collection_sort_columns_run1/2` 共 67 用例（200 58 + 400 9），两次 68 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/wp_collection_sort_columns.rs`（2 个测试覆盖 67 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ew. 分组与多列排序组合（第一百五十三批）

### 已实现

- 查询详情、查询默认及工作包集合支持 groupBy 与 sortBy 组合：分组顺序由 groupBy 列先排，组内/结果排序应用全部 sortBy 条件（含多列）并默认追加 id desc 决胜；分组空结果、分页与组聚合保持既有行为。
- 修复 store 在仅分组且 sort 条件为空（如 valid_subset 剔除全部 sortBy）时缺少 id desc 决胜的问题（追加 wp.id DESC）。
- 验证查询详情 groupBy status/priority/assignee/type + sortBy id/subject/dueDate/priority+id 多列、分页 offset、query1 过滤清空多列排序、查询默认 groupBy+sortBy、工作包集合 groupBy status/priority/assignee + sortBy priority/subject/type/id、项目工作区路径、valid_subset 剔除非法 sortBy/groupBy、showHierarchies 与分组互斥 400、非法排序列 400。

### 限制

- 分组 + sortBy 组合仅覆盖夹具存在的列与常用组合；跨组多列排序与分组排序 tie 边界未穷举；query1 需清空模板过滤器才产生非空结果；自定义字段/派生列分组排序未实现。

### 录制与验证

- 脚本 `tools/reference/record_group_sort_combos.py`（4 线程并发录制）；录制 `evidence/T04/reference/group_sort_combos_run1/2` 共 28 用例（200 24 + 400 4），两次 29 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/group_sort_combos.rs`（2 个测试覆盖 28 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ex. 时间线标签校验（第一百五十四批）

### 已实现

- `timelineLabels` 在工作包集合（全局/项目/工作区）、查询默认与查询详情共用同一解析校验语义：JSON 对象键集合必须恰好为 `left`/`right`/`farRight`（键顺序无关、值类型不限）；重复键后者覆盖且保留首次出现位置。
- 空白值（`null`、空白或空 JSON 字符串、空数组、空对象）视为无标签，查询默认/详情响应 `timelineLabels:{}`，集合自链接保持省略；非空非对象（非空字符串、非空数组、数值、布尔）复现上游 500 InternalServerError；缺键/多键/未知键 400 `Timeline labels is invalid.`（valid_subset 不豁免）。
- 对齐 Ruby JSON gem 常见解析错误文案（空值/空白列号、`{` EOF、字母 token `unexpected token` 与 `unexpected character` 区分、对象缺值/尾逗号），并修复集合构建器此前完全忽略 timelineLabels 的缺口。

### 限制

- 极端 JSON 语法错误（未闭合字符串、缺冒号/逗号、多层嵌套畸形等）未逐项对齐 Ruby JSON gem 文案；`timelineLabels` 仅参与校验，不写入集合响应自链接（与上游 QueryParamsRepresenter 一致）。

### 录制与验证

- 脚本 `tools/reference/record_timeline_labels_validation.py`（4 线程并发录制）；录制 `evidence/T04/reference/timeline_labels_validation_run1/2` 共 60 用例（200 23 + 400 20 + 500 17），两次 61 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/timeline_labels_validation.rs`（2 个测试覆盖 60 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ey. 工作包集合 select 投影（第一百五十五批）

### 已实现

- 工作包集合（全局 `/api/v3/work_packages`、项目/工作区集合与关联候选）支持 `select` 投影：嵌套 CSV 路径解析（方括号/引号去除、逗号与斜杠分层、插入顺序保留与重复路径合并）；顶层字段/链接选择（`*`、self/jumpTo/changeSize/previousByOffset/nextByOffset、_type/count/total/pageSize/offset）；`elements/*` 与 `elements/<字段>` 选择（7 个链接 self/project/status/type/author/assignee/responsible 与 7 个属性 _type/id/displayId/subject/startDate/dueDate/date，里程碑切换 date，空关联链接输出 `{href:null}`）。
- 对齐 PostgreSQL jsonb 输出：key 按长度再字节序排序、冒号/逗号后空格与数组格式；`select` 规范化后写回 self/jumpTo/changeSize/previousByOffset/nextByOffset 链接参数；条件链接为 false 时省略，全部条件链接省略时保留空 `_links:{}`；响应沿用 HAL 头与 service-desc Link。
- 新增 `InvalidSignal` 错误类型与 400 文案（顶层/元素支持列表、无效请求字段按顺序聚合、valid_subset 不豁免）；嵌套 elements 校验先于顶层校验；`select[]=`/`select[foo]=` 等数组/哈希形式复现 500；空值/逗号/空白/仅非空嵌套键返回 `{}`；无 `=` 的 `?select` 回退普通 HAL 响应；无效过滤器错误先于 select 错误；应用层补充 `WorkPackageView.responsible_view`。

### 限制

- 仅工作包集合/工作区集合/关联候选接入 `select` 投影；其他 SQL representer 集合端点及查询默认/详情结果暂未扩展。
- 元素用户链接按 User 路径输出（未区分 Group/PlaceholderUser 主体）；语义工作包标识符 displayId 未支持；深层无效嵌套字段与未来新增 select 字段未复刻；jsonb 字符串转义仅覆盖夹具常见字符。

### 录制与验证

- 脚本 `tools/reference/record_wp_collection_select.py`（4 线程并发录制）；录制 `evidence/T04/reference/wp_collection_select_run1/2` 共 73 用例（200 56 + 400 13 + 500 4），两次 74 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/wp_collection_select.rs`（2 个测试覆盖 73 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2ez. 项目集合 select 投影（第一百五十六批）

### 已实现

- `/api/v3/projects`、`/workspaces`、`/portfolios`、`/programs`、`/projects/available_parent_projects`、`/work_packages/available_projects`、`/work_packages/{id}/available_projects` 接入 `select` 投影，复用 CSV 路径解析/校验与 PostgreSQL jsonb 排序空格输出。
- 支持顶层字段与链接（`*`、self/jumpTo/changeSize/previousByOffset/nextByOffset、_type=Collection/count/total/pageSize/offset）及 `elements/*`/`elements/<字段>`（self/ancestors、_type/id/name/identifier/active/public；ancestors 输出空数组）；保留 filters/sortBy/分页参数并将规范化 `select` 写回各端点自链接。
- SqlFallbackedIndex 端点无值 `?select` 复现上游默认选择 `*,elements/*` 投影（与工作包集合普通 HAL 回退不同）；`select[]`/`select[foo]` 500；空值/逗号/空白/纯嵌套键返回 `{}`；InvalidSignal 顶层/元素支持列表与嵌套优先校验。
- 修复 `time_entries/available_projects` 成功/错误响应 Link service-desc 头（上游该自定义端点无 Link），对齐既有录制与新增回归用例。

### 限制

- 仅覆盖使用 ProjectSqlRepresenter 的 SqlFallbackedIndex 项目端点；time_entries/versions/memberships/queries 的 available_projects 为自定义 ProjectCollectionRepresenter，仍忽略 select（time_entries 以回归用例确认）；principals/groups/placeholder_users/notifications/users/watchers 等其他 SqlFallbackedIndex 集合未接入。
- 嵌套项目 ancestors 非空链未实现（夹具 4 个项目均为空 ancestors）；portfolio/program 非空元素 _type 仅按端点默认类型输出（夹具为空）；项目列表混合 workspace_type 未细分。

### 录制与验证

- 脚本 `tools/reference/record_project_collection_select.py`（4 线程并发录制）；录制 `evidence/T04/reference/project_collection_select_run1/2` 共 61 用例（200 49 + 400 10 + 500 2），两次 62 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/project_collection_select.rs`（2 个测试覆盖 61 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2fa. 用户/主体集合 select 投影（第一百五十七批）

### 已实现

- `/api/v3/users`、`/principals`、`/groups`、`/placeholder_users`、`/notifications` 与 `/work_packages/{id}/available_watchers` 接入 `select` 投影；复用 SqlFallbackedIndex 的无值 `select` 默认 `*,elements/*`、InvalidSignal 顶层/元素支持列表、空值/嵌套规则与 jsonb 排序空格输出。
- 支持顶层字段/链接与 `elements/*`；User 元素 `self/_type/id/name/email/firstname/lastname` 按查看者权限过滤（管理员输出全部，普通用户仅本人输出 email/firstname/lastname）；principals 显式元素白名单为 `self, _type, id, name, email, *`，`elements/*` 仍渲染用户类型完整字段；groups/placeholder_users 空集合元素投影与元素白名单；available_watchers 自链接基路径为 `/api/v3/users`。
- notifications 根选择正常，但任何包含 `elements` 的选择（含无值 select 默认投影）复现上游 500；空结果集合（groups/placeholder_users/notifications）在未选择 count、仅 total 或嵌入 elements 时复现 SQL 聚合零行 500（如 `select=self`、`select=`、`select=total,self`），count/仅 total/嵌入 elements 正常 200。
- watchers 集合继续忽略 `select`（上游自定义 UnpaginatedUserCollectionRepresenter）。

### 限制

- 夹具 principals 仅含 User 主体且 groups/placeholder_users 为空；principals 混合列表中 Group/PlaceholderUser 的非空元素类型与字段渲染未验证；groups/placeholder_users 非空元素仅按名称/ID 实现且省略 email。
- 用户 email/firstname/lastname 可见性按管理员或本人判断，未覆盖非管理员全局 view_user_email/manage_user 自定义角色；available_watchers 仅管理员成功路径（普通成员不可见夹具工作包 5）。
- Actions 目录等其余 SqlIndex 端点的 select 投影未验证。

### 录制与验证

- 脚本 `tools/reference/record_principal_collection_select.py`（4 线程并发录制）；录制 `evidence/T04/reference/principal_collection_select_run1/2` 共 58 用例（200 36 + 400 12 + 403 1 + 404 1 + 500 8），两次 59 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/principal_collection_select.rs`（2 个测试覆盖 58 用例 + 两次录制一致性，逐字节比对响应体、核心响应头并严格核对 `link` 头有无）：通过。

## 2fb. Actions 集合 select 投影（第一百五十八批）

### 已实现

- `GET /api/v3/actions` 接入 `select` 投影（恢复第 158 批中断改动并补齐验证）：无值 `select` 默认 `*,elements/*`；顶层有效选择与 `elements/*`；Action 元素白名单 `self, _type, id, *`，元素字段为字符串 `id`、`_type:"Action"`、`_links.self = {api_root}/actions/{id}`；空选择/逗号/空白/嵌套路径输出 `{}`；`select[]=*` 复现上游 500；bogus 与混合非法选择输出 InvalidSignal 支持列表文案；匿名/无效凭据保持 401。
- 公共测试夹具抽取到 `crates/compat-tests/src/lib.rs`（数据库 URL 解析、录制目录、默认路由、用例加载与逐字节断言），新增测试目标直接复用，不再复制约 190 行样板。

### 限制

- 仅覆盖夹具中的 89 个内置 Action 目录与 admin/member/share/outsider 角色；Action 动态注册、非默认语言错误文案与自定义 `filters` 组合未展开。

### 录制与验证

- 脚本 `tools/reference/record_actions_collection_select.py`（4 线程并发录制）；录制 `evidence/T04/reference/actions_collection_select_run1/2` 共 42 用例（200 33 + 400 6 + 401 2 + 500 1），两次 43 个文件逐字节一致。
- 兼容测试 `crates/compat-tests/tests/actions_collection_select.rs`（2 个测试覆盖 42 用例 + 两次录制一致性，经共享夹具逐字节比对状态、响应头与响应体）：通过。

## 3. 验证

- 兼容测试 `crates/compat-tests/tests/root_me.rs`（2 个测试覆盖 18 用例，关闭测试身份头，真实 Token/会话请求只读夹具库，逐字节比对响应体与核心响应头）：通过。
- `tools/verify_t04.sh` 日志 `evidence/T04/cargo-verification.txt`：fmt/clippy 通过；测试发现遍历 `crates/compat-tests/tests/*.rs` 全部 169 个测试目标（逐一 `--list`，发现 352 个集成测试 + application 5 + web 3 = 360，无漏项、零测试目标或跳过），并从被忽略的 `.data/fixture_database_url` 导出只读夹具库 DS；`cargo test --workspace --locked` 共 **360 passed / 0 failed / 0 ignored**（187 个 test result 套件行）。

## 4. 未完成（T04 其余）

- 工作包集合的 subprojectId/onlySubprojectId/projectPhaseDefinition 过滤器已覆盖校验与根项目路径（见 2en）；夹具无嵌套项目导致子项目成功分支与项目阶段非空关联路径仅按 SQL 实现未录制。
- 周期会议 occurrence 子端点已覆盖 open/cancelled 持久对照及 upcoming/past 实现与错误路径持久对照（有效 upcoming/past 因依赖当前时间仅做临时逐字节验证，见 2dw、2dx）；occurrence init/cancel 写操作与 working_days 精确例外未实现。
- 会议列表已覆盖 MeetingQuery 全部过滤器校验与排序及非空结果（见 2du、2dv）；`time` 有效结果依赖当前时间未纳入持久录制，会议模板/取消状态可见性、会议大纲与写操作未验证。
- 用户读取余项：`GET /api/v3/users` 的自定义字段过滤器与排序、`select` 投影、非管理员邮箱可见性与全局角色授权；`group` 排序仅覆盖夹具空结果。
- 项目读取余项：`/api/v3/projects` 的动态自定义字段过滤器（`customFieldN`）与 `select` 投影；`userAction` 与阶段门动态过滤器已覆盖（见 2eb）；复杂 Markdown 渲染、父子层级（ancestors/parent）、自定义字段注入（导出扩展名见 2dm）。
- 工作包读取余项：详情非空嵌入/时间戳历史查询、表单/创建/描述接口与工作包列表的自定义字段等动态 groupBy 列、动态自定义字段列与过滤器/分组/排序组合的多错误聚合仍待实现；工作包集合 valid_subset 已覆盖 status/subject/description/未知过滤与列/高亮/排序/分组清理（见 2eq），其余过滤器 valid_values! 清理、完整可排序列与关联候选 valid_subset 上游 500 原因未实现/未验证；timelineVisible 参数未验证。
- 查询/视图/筛选/排序列/分组、用户偏好独立端点、非网格容器附件元数据、关系/活动，以及 34 个模块的扩展读取入口（通知列表过滤校验与排序已覆盖，见 2do）。
- 分类 `defaultAssignee` 链接；版本 `shared_via_work_packages`、非空 plain 描述、不可见项目 undisclosed URN、更多目录/CustomField 注入（列表 status/sharing/name 校验与 id/name 排序已覆盖）。
- Wiki 页面非空附件元素与 direct uploads 的 `prepareAttachment` 链接；新闻复杂 Markdown 描述（列表 project 过滤与 id/createdAt/updatedAt 排序已覆盖）。
- 成员关系已覆盖非管理员 view_shared_work_packages 共享工作包成员详情、空列表与 404/401/尾斜杠（见 2eg）；非管理员 view_members 成功路径、更多共享实体类型、Group/PlaceholderUser 主体、全局成员；真实组/阻断用户下的组层级与 blocked 过滤器、非 firstname_lastname 姓名排序，以及成员自定义字段/select 等细项。
- 阶段只读端点已覆盖列表过滤/排序校验、权限与分页（见 2dt）；非活跃阶段与非管理员带 view_project_phases 项目样本未实测。
- 帮助文本非空元素表示（editText/attachments 链接、复杂 Markdown、自定义字段可见性）与 OAuth 应用的 integration/非 SystemUser 所有者未验证。
- 关系详情已实现并覆盖管理员 3 个样本与 10 个错误/权限用例；夹具无项目 3 关系，非管理员成功详情、其他关系类型详情、排序键 `involved` 与非 follows 关系类型标签尚未验证。
- 标签接口已覆盖夹具 5 条标签的名称过滤（~/**/!~、LIKE 转义、过滤后分页）与排序校验（见 2dq）；无权限用户对缺失/非法 ID 的错误优先级、标签写操作与其他 LabelQuery 能力未验证。
- Principals 列表已覆盖 PrincipalQuery 已注册过滤器校验/排序与夹具 User 主体成功路径（见 2ea）；仍限夹具无 Group/PlaceholderUser 主体，工作包角色 mentionable 分支、mentionableOnMessage 成功路径、其他 user_format 排序与 select 投影未覆盖；StringObjects 仅覆盖 410/400/鉴权路径。
- 工作包详情已覆盖管理员与项目成员/共享成员成功路径及权限裁剪（28 用例），并支持 children 链接、基于后代工作包的派生起止日期以及非空 parent/ancestors 链接；revisions 链接、watch/unwatch 监听者分支、项目自有类型变体 configureForm、语义标识符、非整天工时格式、自定义字段与工作包列表/表单等仍未实现。
- Groups 与 PlaceholderUsers 夹具为空，非空表示与全局角色路径未验证；PlaceholderUsers 与 Groups 的列表过滤/排序校验均已覆盖（见 2dp、2ds）。
- 工作包关系子资源仅实现 GET 308 重定向（POST 创建关系未实现）；监听者集合在夹具中为空，非空监听者用户元素、POST/DELETE watcher 未验证；附件集合在夹具中为空，非空附件元素、上传与 prepare 未实现/验证。
- available_watchers 已覆盖非公开项目成员/共享成员规则、分页与 UserQuery filters/sortBy（见 2dy）；公开项目分支、已监听者排除路径、select 投影与用户自定义字段过滤器未验证/未实现；available_assignees 的 PrincipalQuery filters/sortBy 已覆盖（见 2dz）。
- 工作包活动仅覆盖初始日志与会议议程新增 cause 的详情格式化；中间变更日志、非空备注、其余详情字段/ cause 类型、非 UTC 时区/非默认日期时间格式未实现/未录制。
- 单个活动详情已对齐非 WorkPackage 日志的上游 500 行为与可见性/404/401 路径（见 2ep）；非 WorkPackage 活动真实表示、非空备注与变更日志未实现/未录制；活动附件与表情回应子资源仅覆盖空集合，非空元素与写操作未实现/未验证。
- available_assignees（工作包级与项目级）已覆盖管理员成功路径与 PrincipalQuery filters/sortBy（见 2dz）；仅夹具单用户/空集合，Group/PlaceholderUser 主体、多用户排序、非管理员成功路径与公开项目分支未验证。
- 用户偏好读取覆盖默认设置与单条通知，非管理员全局 manage_user、用户自定义 settings 行与 PATCH 更新未验证/未实现。
- 时间条目已覆盖空集合与已注册过滤器的校验、链接规范化、排序键与错误路径（见 2dr）；非空元素表示、真实过滤/排序 SQL 结果、详情/活动类型与写操作未实现/未录制。
- 查询可用项目仅覆盖夹具中的管理员固定顺序（4 项目）与非管理员单项目可见性（1 项目），分页参数被忽略；筛选/排序、非管理员多项目、CSV/XLS 导出与自定义字段未验证。
- 时间条目活动仅覆盖管理员读取全局共享活动（夹具仅项目 1 启用 costs 模块且无激活覆盖行）；非管理员带时间权限的成功路径、非共享活动、项目级激活覆盖行、多项目顺序与活动列表/写操作未验证。
- 时间条目可用项目仅覆盖管理员在项目 1 的成功路径；非管理员带时间权限的成功路径、ProjectQuery 其余过滤器/排序、select 投影与 CSV/XLS 导出未验证。
- 成员与版本可用项目仅覆盖管理员（4 个活跃项目）；非管理员带 manage_members/manage_versions 权限的成功路径、ProjectQuery 其余过滤器/排序、select 投影与 CSV/XLS 导出未验证。
- 工作包可用项目（创建与编辑）仅覆盖管理员成功路径；非管理员带 add_work_packages/edit_work_packages/move_work_packages 权限、共享角色编辑成功路径、ProjectQuery 其余过滤器/排序、select 投影与 CSV/XLS 导出未验证。
- 工作包修订仅覆盖空集合（夹具无 repositories/changesets）；非空 Revision 表示与 changesets 可见性未实现。时间条目详情仅覆盖 404 路径（夹具无时间条目），非空详情表示未实现/未验证。
- 可指派父项目仅覆盖管理员与全 project 类型、无层级夹具；program/portfolio 父级过滤与后代排除未验证，非管理员成功路径、`of` identifier、非法 `workspace_type`、ProjectQuery 其余过滤/排序/select/导出未验证。
- 项目配置仅覆盖 `enabledInternalComments=false`；true 值与 Enterprise 授权交互、非活跃项目管理员访问与其他项目级配置覆盖项未验证。
- 项目级类型/分类集合未覆盖过滤器/排序参数（项目版本集合已覆盖 filters/sortBy/groupBy，见 2eo）；跨项目共享版本、嵌套项目层级、非管理员 manage_types/manage_versions 成功路径与非空分类 defaultAssignee 仍未验证。
- 星期/非工作日仅覆盖 week 列表/详情与空 non_working 集合/404 详情；日期范围依赖的 `/days` 与 `/days/{date}`、非法日期 400、本地化星期名、非空非工作日元素与 filters 未验证/未实现。
- 视图列表已覆盖 `project`/`type` 过滤与 `sortBy=id`；非管理员可见视图非空路径、自有/全局/私有查询可见性、非标准/新增视图类型与视图写操作仍未验证/未实现。
- Wiki 页面附件仅覆盖空集合（夹具附件挂 Grids::Grid）；非空 Attachment 元素、上传/prepare 与含 Wiki 页面的项目成员成功路径未实现/未验证。
- 工作包提醒仅覆盖空集合（夹具 reminders 为空）；非空 Reminder 表示、upcoming_and_visible_to 过滤、POST 创建与多提醒冲突未实现/未验证。
- 共享成员列表已覆盖 `MemberQuery` 过滤与排序（见 2dl）；仍限夹具 1 条非继承 WorkPackage 共享样本，其他实体共享、多角色/继承角色、Group/PlaceholderUser 主体与写操作未实现/未验证。
- 查询元数据已覆盖 v18.0.2 默认注册表（53 列含 7 个动态 relationsToType、11 个 RelationOfType 与 RelationChild，12 分组键、51 操作符、66 过滤器、27 可排序列 × 双方向）；自定义字段列/过滤器（正则登记）、插件/运行期注册变化、本地化标题与非英文语言未实现/未验证。
- 查询过滤器已覆盖注册表 66 项与英文 human_name；各新条目的权限/错误组合未逐项录制，自定义字段过滤器与本地化未实现/未验证。
- 过滤器实例 schema 已覆盖 50 个基础过滤器与 category/budget/sharedWithMe 模板（单条 status/assignee/priority 保留既有结构，其余走 v18.0.2 录制模板；category/budget 复现上游 500）；自定义字段过滤器、动态选项值/操作符依赖、form_embedded、权限对单条 schema 的内容影响与非录制角色组合未实现/未验证。
- 帮助文本附件仅覆盖 404/400/鉴权路径（夹具 attribute_help_texts 为空）；非空 Attachment 元素、上传/prepare 与可见帮助文本成功路径未验证。
- 时间条目 schema 仅覆盖静态 schema 与管理员成功路径；非管理员带时间权限成功路径、自定义字段注入、依赖项与 form_embedded 未验证。
- 工作区集合 GET 与项目/工作区详情及嵌套读取别名（含尾斜杠、workspaces.csv/xls/pdf/atom）已覆盖（见 2eh）；workspaces 的 PATCH/DELETE/update_form 等写入别名、.json/.xml 格式后缀与非默认 url_root 未实现/未验证。
- 用户工作时间/非工作时间集合仅覆盖权限/鉴权、空集合与 `year` 参数路径；非管理员带 `manage_working_times` 成功路径、极端年份、非空持久夹具样本与 POST/PATCH/DELETE/单条 GET 未实现/未验证。
- 值 schema 仅覆盖 startDate/dueDate/date/note 四个静态属性；提醒与通知集合夹具为空，非空 Reminder/Notification 元素与 detailsSchemas 未实现/未验证；通知列表过滤校验、链接规范化与排序已覆盖（见 2do），非空通知行的过滤/排序 SQL 结果未验证。
- 日期集合仅覆盖固定/单端 date 区间与 working 过滤；无过滤器默认当前月（依赖运行日期）、相对日期操作符与本地化星期名称未实现/未验证。`GET /api/v3/days/{date}` 已实现默认月作用域校验，但成功路径因随时间漂移未纳入持久录制。
- 工作时间/非工作时间单条 GET 仅实现读取与 404/鉴权持久用例，夹具为空故成功路径仅作一次性临时数据对照；PATCH/DELETE 与其他写操作未实现。
- Capabilities 列表与详情已覆盖四类过滤器、可见性、select 四种投影、分页与能力标识符（见 2ee）；仍限静态 89 条 Action 元数据、非默认 select 树、Group/PlaceholderUser 与 program/portfolio 上下文未验证。Capability global 静态上下文已覆盖；AI 文本动作仅空集合；revisions/custom_fields/custom_options/posts 详情仅覆盖 404/鉴权路径，非空元素、custom_fields 层级 items 与 posts 附件未实现/未验证。
- 查询详情已覆盖全局查询 1/2 与项目查询 3–28（26 条项目查询含项目嵌入、非空 WorkPackageCollection、结果 schema 嵌入、分组与 manualSorting/query_id 参数）；查询详情 GET 查询串覆盖 pagination/filters/sortBy/columns[]/highlightedAttributes[]/showSums/showHierarchies/includeSubprojects/timelineVisible/highlightingMode/timelineZoomLevel/valid_subset 与规范自链接（见 2ei），并覆盖 groupBy 分组/分组合计/层级互斥（见 2ek）及多值/用户/分类分组补全（见 2el）；displayRepresentation/timelineLabels/timestamps 基础参数已覆盖（见 2em）；valid_subset 列/高亮/过滤/排序/分组清理与结果高亮省略见 2es；多列结果排序已覆盖属性列映射与 id desc 决胜（见 2et、2eu），分组与多列排序组合已覆盖（见 2ew）；历史时间戳求值、select 投影、真实成本聚合、非空版本多值组合、自定义字段/派生列排序与 star/unstar 等写路径未实现/未验证。
- 查询默认端点（/queries/default 与 workspaces/projects 别名）已覆盖 columns[]/highlightedAttributes[]/groupBy/timelineVisible/timelineZoomLevel/highlightingMode/valid_subset 与规范自链接（见 2ej）；valid_subset 清理语义与 Grape 布尔解析见 2es（其余过滤器 valid_values! 部分清理待续）；timelineLabels/displayRepresentation/timestamps 多值/select 投影与非默认 url_root 未验证。
- AI 文本动作子资源仅覆盖空集合与权限/参数错误；AI 运行、OAuth Client、自定义字段层级 items 详情夹具为空仅覆盖 404/403/400/鉴权路径，非空元素、层级列表参数与成功运行表示未实现/未验证。
- 共享详情仅覆盖夹具中的单条非继承 WorkPackage 共享（id 5）；继承角色/多角色、其他实体共享、Group/PlaceholderUser 主体与更多可见性分支未实现/未验证。
- 视图详情仅覆盖夹具 8 条项目视图的 admin 读取；视图写操作、非管理员可见项目视图与更多查询过滤器/嵌入配置未实现/未验证。
- Actions 目录为 v18.0.2 静态 89 条 action 列表（含重复项），仅支持 id 过滤与默认 select；插件权限动态变化、其他过滤/排序与自定义 select 字段未实现/未验证。
- 会议读取已覆盖夹具 5 条可见非模板会议的分页、默认排序、`project` 过滤与 `id`/`startTime` 排序（见 2du）；其余 MeetingQuery 过滤器（time/attended/invited/author/dates/type/title/state）、会议大纲与写操作未实现/未验证（重复会议列表过滤/排序已覆盖，见 2dn）。
- 会议子资源仅覆盖 81 个录制用例：结论夹具为空，非空结论表示/作者/工作包嵌入仅按源码实现未验证；会议附件元素恒为空（仅 total 计数），非空附件/过滤排序/上传未实现；议程项 upvote/downvote 仅 vote_based 分支未在夹具验证；议程笔记 Markdown 仅段落与加粗；议程项/章节/结论写操作未实现；工作包议程项通过 meeting_outcomes 间接关联的分支夹具为空未验证。
- 表单 Schema 仅覆盖 meetings/memberships/projects(workspaces)/users/work_packages sums 五个默认 root schema（45 用例）；自定义字段注入、项目 _attributeGroups 非空、form/form_embedded 及动态扩展未实现/未验证；schema 属性为 v18.0.2 静态集合。
- 周期会议仅覆盖列表与详情（40 用例含版本工作区）：filters/sortBy 未实现，occurrence 子端点因 upcoming/past 依赖当前时间未实现/未录制；monthly*/iterations/location 非空与非管理员链接裁剪未验证。项目/工作区版本集合已覆盖 filters/sortBy/groupBy 校验、多错误聚合与自链接原样参数回写（见 2eo）；全局 `/api/v3/versions` 已对齐同一查询语义与规范化自链接（见 2er）；非管理员非空版本、非 none 共享范围与 locked/closed 状态未在夹具验证。
- 空集合子集（85 用例）覆盖 documents/项目预算/小时费率/sprints/工作包 file_links 与 budgets/rates/sprints/file_links 的 404 详情：夹具对应表均为空，非空元素表示、filters/sortBy 校验、写入与 budgets/portfolios/programs 其余嵌套端点未实现/未验证。
- 第六十五批（55 用例）覆盖 portfolios/programs 空列表与详情 404、custom_actions 权限 403/404、notification details/attachment uploaded/users schema/posts attachments 的 404 路径；上述夹具均为空，非空表示与写入未实现。
- 第六十六批（84 用例）覆盖 storages/project_storages/file_links 的空集合与 404/400/鉴权路径、capabilities 404、工作包评论表情回应空集合与 versions/schema 403；夹具为空，未实现非空表示或真实存储适配器。
- 第六十七批（84 用例）覆盖 repository_branches/commits/issues/merge_requests/pipelines 详情 404/400/鉴权与工作包四个仓库子资源的 403/404 路径；夹具仓库为空、项目未启用 repository 模块，非空表示与成功集合未验证。
- 第六十八批（39 用例）单个工作包 schema 使用 15 套录制模板与按权限/模块选择的非编辑者转换；自定义字段、类型变体配置变更、模块组合、ETag 与 schema 集合端点未实现/未验证。
- 第六十九批（37 用例）项目查询 3–28 覆盖夹具查询使用的过滤器（status open/=/type/assignee/parent/targetVersion/manualSort ow）、排序（id/status/manualSorting）与 status 分组、结果 WorkPackageCollection/schemas 嵌入与导出链接；其余查询过滤器/排序/分组、查询 URL 参数覆盖、非管理员成功路径、分页与查询写路径未实现/未验证；children 顺序按 PostgreSQL 物理堆顺序匹配上游无序关联。
- 第七十批（62 用例）工作包列表与关联候选覆盖默认/显式 filters、id/status 多列排序、分页（含 pageSize 0/-1 与越界页）、schemas/representations 链接权限与 relatable relates/typeahead；sums、columns/groupBy 等参数、其他 relate 关系类型、公开项目角色、项目层级与候选自定义 filters 未实现/未验证。
- 第七十一批（29 用例）默认查询覆盖全局/工作区默认 Query 表示、项目嵌入、过滤/排序/分页参数、save_queries 链接裁剪与结果集合；valid_subset、sums、其他查询参数/过滤器、queries/schema 与 filter_instance_schemas 未实现/未验证。
- 第七十二批（24 用例）合计与 sums schema 覆盖非分组 totalSums 聚合（工时/故事点/加权完成率/费用零值及成本模块字段集合）、默认查询与关联候选嵌入合计及 sums schema 权限；分组合计、真实成本聚合、自定义合计字段与其他完成率模式未实现/未验证。
- 第七十三批（8 用例）查询列表覆盖管理员 28 条查询元素与 member/share 空列表、outsider 403、401 鉴权与会话过期；集合过滤/排序参数、非管理员非空可见查询与查询写操作未实现/未验证。
- 第七十四批（66 用例）过滤/查询 schema 覆盖 filter_instance_schemas 集合（全局/工作区数字 id 与 identifier、多角色权限/404/401）、单条扩展模板（category/budget 复现 500、未知 ID 404）与 queries/schema（public.writable、嵌入 filtersSchemas、self 链接）；schema 模板为夹具静态捕获，自定义字段/动态选项值与查询写操作未实现/未验证。
- 第七十五批（61 用例）网格与附件覆盖 grids 列表分页/权限、网格详情、网格附件集合与附件元数据详情（容器可见性、400/401/404/会话路径）；网格与附件响应体为夹具静态模板，通用网格部件/YAML 动态序列化、Markdown 实时渲染、附件内容下载与 WorkPackage/Wiki/Meeting 等容器可见性未实现/未验证。
- 第七十六批（33 用例）工作包 schema 集合覆盖 filters 校验（400/500/空集合）、项目-类型对顺序/重复/缺失过滤、各角色项目可见性与会话路径；元素复用现有静态 schema 模板，动态 schema 依赖与项目可见但无 view_work_packages 权限分支未实现/未验证。
- 第七十七批（27 用例）工作包集合过滤新增 id/project/priority/author/subject/description 与 version 别名归一化，覆盖多角色可见项目校验、组合过滤、工作区路径与 400 错误分支；日期/可选关系/自定义字段过滤及 columns/groupBy 等参数未实现/未验证。
- 第七十八批（14 用例）工作包集合分组覆盖 groupBy=status/assignee、组内合计、分组顺序与分页/工作区/成员路径、showHierarchies 互斥校验；其他可分组列、columns/highlightedAttributes/timestamps 参数与真实成本聚合未实现/未验证。
- 第七十九批（16 用例）工作包集合列与高亮参数覆盖 columns[]/highlightedAttributes[] 校验与链接回写、重复参数/大小写别名、与 filters/groupBy 组合、工作区/成员路径及非法列/高亮错误；非括号 columns 参数、默认列省略、子集外列与 timestamps 等未实现/未验证。
- 第八十批（15 用例）工作包集合扩展分组列覆盖 priority/type/project/author/responsible/category 分组、组内合计、排序与工作区/成员路径；version/labels/自定义字段等分组列与多值分组键未实现/未验证。
- 第八十一批（236 用例）查询元数据全量覆盖 53 列（含特殊关系列）、12 分组键、51 操作符、66 过滤器与 54 排序项；自定义字段元数据、运行期注册变化与本地化未实现/未验证。
- 第八十二批（14 用例）工作包集合多值分组覆盖 targetVersions/observedInVersions/labels/percentageDone 与组内合计、排序、工作区和成员路径；自定义字段分组、groupBy=version 单版本模式与非 ASCII 排序未实现/未验证。
- 第八十三批（20 用例）工作包集合日期过滤器覆盖 startDate/dueDate 的 =d/>d/<d/<>d/!* 与 createdAt/updatedAt 的 =d/>d/<d/<>d（UTC 日界、datetime_past 语义、400 操作符/非法日期）；相对日期操作符（t/w/t+/t- 等）、datetime !*、非 ISO 日期格式、时区/本地化与边界组合未实现/未验证。
- 第八十四批（30 用例）工作包集合列/高亮参数覆盖 49 个有效列（30 属性列、11 关系类型列、relationChild、7 个动态 relationsToType 类型列）、驼峰/下划线/特殊别名规范化、重复列去重、c[]/column_names[] 别名、非括号 highlightedAttributes 末值生效与 12 个非法列/高亮路径；非括号 columns/c/column_names 单值参数上游 500 行为、多个非法列 422 MultipleErrors 聚合、空数组 highlightedAttributes[]= 与自定义字段列未实现/未验证。
- 第八十五批（44 用例）工作包集合列表类过滤器覆盖 assignee/responsible/category 的 `=`/`!`/`*`/`!*`、角色化主体可见范围校验、me 值、别名归一化、空值/非法值/操作符 400 与 category 无项目上下文 500；其他列表过滤器操作符扩展、-1 特殊值、Group/PlaceholderUser 主体与全局角色非管理员路径未实现/未验证。
- 第八十六批（49 用例）工作包集合数值/布尔过滤器覆盖 percentageDone/estimatedTime/duration 的 `=`/`!`/`>=`/`<=`/`*`/`!*` 与 isMilestone 的 `=`/`!` + `t`/`f`、别名归一化、整数/空白/多值校验、estimated/duration 特殊空值与里程碑排除语义及工作区/成员组合路径；storyPoints/remainingTime/budget/自定义字段等其余过滤器、特殊整数字面量与多值排序边界未实现/未验证。
- 第八十七批（60 用例）工作包集合扩展列表过滤器覆盖 type/priority/author 的 `=`/`!`/允许值/空白/重复/`-1`/`me` 与仅 User 主体范围、status 的 `o`/`to_do`/`in_progress`/`c`/`*`/`=`/`!` 及状态类别 SQL、NULL 包容与别名归一化；project rolled_up_types 差异化、parent/watcher/version/关系/自定义字段过滤器未实现/未验证。
- 第八十八批（27 用例）工作包集合父级过滤器覆盖 parent/parent_id 的 `=`/`!`、可见工作包候选校验、工作区子树范围、`{id}`/`templated` 占位值与数字混合、重复值、错误聚合与 NULL 包含语义；语义标识符解析、watcher/version 其余操作符、关系/自定义字段过滤器与 timestamps/select 未实现/未验证。
- 第八十九批（40 用例）工作包集合版本类过滤器覆盖 targetVersion/observedInVersion 的 `=`/`!`/`*`/`!*`/`o`/`c`/`l`、可见版本/项目共享版本候选校验、`-1`、别名归一化、错误文案及工作区/成员路径；closed/locked 状态空结果路径已录，watcher、关系/自定义字段过滤器与 timestamps/select 未实现/未验证。
- 第九十批（24 用例）工作包集合 watcher 过滤器覆盖 `=`/`!`、`me`/可见 User 候选与 view_work_package_watchers 权限、空白/非法/重复校验、管理员与普通成员及工作区路径；夹具无 WorkPackage 观察记录，非管理员有权限时的项目白名单/混合 OR 语义与关系/自定义字段过滤器、timestamps/select 未验证。
- 第九十一批（56 用例）工作包集合关系过滤器覆盖 11 个关系键及其 `_id` 别名、HugeList 校验与错误聚合、占位值、重复值、工作区可见范围及 precedes/follows 非空结果；夹具仅有 follows 关系，其余关系类型仅验证 0 与全部路径，无向混合样本、多关系组合、语义标识符与自定义字段过滤器、timestamps/select 未实现/未验证。
- 第九十二批（43 用例）用户列表过滤器覆盖 name/anyNameAttribute（含邮箱与 unaccent）、member/membership（项目级成员关系整数校验）、group、blocked 及未知过滤器短语文案；name/group 排序、consented_at、自定义字段、非管理员邮箱权限与用户组非空场景未实现/未验证。
- 第九十三批（17 用例）用户列表覆盖 sortBy `name` 升降序/多键/非法方向与 `consentedAt` 的 `=d/>d/<d/<>d` 绝对日期（UTC 日界、单端开放、400 文案）；consented_at 相对操作符、group 排序、`select` 投影与自定义字段过滤器未实现/未验证。
- 第九十四批（60 用例）项目列表新增 public/templated/favorited/favored 布尔单值、name、id、projectStatusCode 过滤器及错误聚合与组合路径；其余项目过滤器/排序、非管理员与公开/模板/收藏非空场景未实现/未验证。
- 第九十五批（29 用例）工作包集合文本/附件过滤器覆盖 subjectOr（`**` 分词+ID OR）、comment（`~`/`!~` 审计备注）、search（`**` subject/description/comment OR）与 attachmentFileName/attachmentContent（`~`/`!~`）；TSV 分词、内部备注权限分支、自定义字段与附件非空样本未实现/未验证。
- 第九十六批（44 用例）工作包集合覆盖 ancestor/ancestor_id 层级后代、memberOfGroup 组成员映射与 assignedToRole 角色成员映射（`=`/`!`/`*`/`!*`、项目上下文、NULL 包容与错误聚合）；空用户组、非管理员角色范围、实体成员角色与语义标识符未验证。
- 第九十七批（29 用例）工作包集合覆盖 `label`（标签子查询与 `-1`）、`datesInterval`（`<>d` 三段区间/单端/单日、下界空白 500 复现）；非管理员标签范围、相对日期操作符、自定义字段与共享过滤器未实现/未验证。
- 第九十八批（46 用例）工作包集合覆盖 `sharedWithMe`、`assigneeOrGroup`（组扩张与 `*`/`!*` 500 复现）、`sharedWithUser`（可见项目范围、`=`/`&=`/`*`、`me`、可分享主体校验）；多共享场景/分组主体/非管理员权限边界自定义字段与 timestamps/select 未实现/未验证。
- OpenAPI/spec 端点、ETag、条件请求与 304 已覆盖（见 2ec）；HEAD 406、非默认 host_name/protocol 的 servers URL、完整 168 语言目录与 HTTPS 头像 URL 校验未覆盖。
