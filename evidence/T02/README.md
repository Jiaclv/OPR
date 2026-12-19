# T02 Rust 工程与状态接口对照验证

完成日期：2026-12-16。Rust 工作区位于 `D:\电力\天网赛博坦\openproject-rs`。

## 1. 交付内容

- Cargo 工作区 9 个成员：`domain`、`application`、`store`、`web`、`jobs`、`cli`、`collab`、`ui`、`compat-tests`（独立测试成员包，`tests/statuses.rs`）。
- 固定 Docker 构建器 `oprs-builder:1.90`（`rust:1.90-slim-bookworm@sha256:64232e65...`，rustfmt/clippy/wasm32 目标）；全部命令通过 `--locked` 使用提交的 `Cargo.lock`。
- 已实现 `GET /api/v3/statuses` 与 `GET /api/v3/statuses/{id}`：
  - HAL+JSON 字段与顺序、颜色 hexcode、空值、错误体与状态码；
  - 状态可见范围两层授权（`authorize_in_any_work_package` + `Status.visible`），SQL 复刻 `Project.allowed_to`、`WorkPackage.allowed_to`、共享成员与内置角色规则；
  - 正常/错误响应头（Content-Type、Cache-Control、Link、Vary、X-Content-Type-Options、X-Frame-Options、WWW-Authenticate、CSP 存在性）；
  - 相对 URL 根前缀（`/opref`）与语言选择（用户语言优先，其次 Accept-Language；已内置 en/de/zh-CN 错误文案；完整 168 语言目录待 T10/T07）；
  - 合法授权开关 `Entitlements.readonly_work_packages`（默认关闭，与无 EnterpriseToken 的上游一致）。
- T02 身份输入：仅在 `OPRS_ENABLE_TEST_IDENTITY=1` 时接受 `x-oprs-test-user` 头查库；默认关闭。真实 API Token（HMAC-SHA256 + pepper）、会话、登录与撤权在 T03 实现并用真实身份重跑 S04。

## 2. 原版录制（隔离参照 opref，v18.0.2 上游，无本地解锁覆盖层）

- A/B 数据各 26 个用例，各连续录制两次（`A_run1/2`、`B_run1/2`）；两次录制 manifest 与响应体完全一致。
- 相对根 `/opref`（冷缓存）7 个稳定用例录制两次（`prefix_run1/2`），两次一致。
- 每个用例保存：状态码、选定响应头、原始响应体、规范化 JSON 与哈希。全部位于 `evidence/T02/reference/`。
- 关键上游行为发现：
  1. `allowed_in_any_work_package?` 经 `allowed_in_any_project_scoped_entity?` 短路为 `allowed_in_any_project?`：第二项目成员 `ref_p2member` 在所属项目无工作包时仍可访问状态集合（首次 Rust 实现返回 403，已按原版修正）。
  2. 仅单条工作包分享用户在项目层无权限：集合 200 但 total/count 为 0，详情 404；无权限用户 403 `MissingPermission`；匿名与错误凭据 401 `Unauthenticated`（响应头不同）。
  3. 相对根实例冷缓存下集合/元素 self 链接带 `/opref`，但 `Link: </api/v3/openapi.json>` 不带前缀，OAuth `resource_metadata` 带前缀；热缓存下原版会因缓存键不含脚本名前缀返回旧链接（上游缓存缺陷）。Rust 始终生成与前缀一致的正确链接，作为已说明的改进差异。
  4. 未认证失败分支在参照端存在线程本地 locale 泄漏，带 Accept-Language 的匿名/无效凭据消息两次录制不稳定；已记录在 `reference/nondeterministic-anonymous-locale.md` 并从确定性断言剔除，稳定无头用例保留。

## 3. 验证命令与结果

```powershell
# 需要 oprs-builder:1.90 与运行中的 opref-db-1（夹具库 oprs_fixture_a/b）
docker run --rm --network opref_backend -v "${PWD}:/work" -v oprs-cargo:/usr/local/cargo -v oprs-target:/work/target -w /work oprs-builder:1.90 sh /work/tools/verify.sh
```

`cargo-verification.txt` 记录：

- `cargo fmt --all -- --check`：通过
- `cargo clippy --workspace --all-targets --locked -- -D warnings`：通过
- `cargo test --locked -p compat-tests --test statuses -- --list`：发现 8 个测试（s01–s08），无跳过
- `cargo test --workspace --locked`：compat-tests 8 passed；application 3 passed；web 2 passed；其余 crate 0 tests；0 failed / 0 ignored

兼容测试逐字节比对 Rust 响应体与录制原文，并核对状态码、7 个响应头与 CSP 存在性。

- 故意改错验证：`.data/mutation/reference/A_run1/S01_list_admin.json` 改写期望值后，定向测试 `s01_collection...` 失败（`S01_list_admin: body mismatch`，退出码 101，见 `mutation-failure.txt`）；复原后同一测试通过（`mutation-restored.txt`，退出码 0）。
- 断开旧服务后的独立实测：停止 `opref-web-1`/`opref-proxy-1` 后（18081 连接拒绝），以独立进程运行 `oprs-web` 只读连接夹具库：`live-A.json` 26/26 通过、`live-B.json` 26/26 通过，失败 0；A/B 输出随夹具改变（`s08` 断言 5 个代表性用例响应不同）。`/opref` 前缀实测由数据库集成测试覆盖（7 个用例逐字节一致）。

## 4. 未完成 / 待后续

- S04 在 T02 只验证请求处理与失败分支；后续 T03 首批已用真实 API Token 重跑 API 客户端部分（见 `evidence/T03/README.md`），浏览器表单登录与会话链仍待 T03 其余范围完成。
- 语言文案仅内置 en/de/zh-CN 四类 API 错误，完整 168 语言目录与前端语言包属 T10/T07。
- 仅两个状态接口完成；T03–T10 其余范围尚未迁移。
- 参照端数据库/文件备份恢复仅覆盖隔离夹具；生产规模演练属 T08/G07。

## 5. 复验与新版验证入口（2026-12-19）

状态：**本地通过**（清单 `evidence/inventory/T02.csv` 15/15）。

### 5.1 验证入口调整

- 旧入口：`tools/verify_t04.sh` 对 `crates/compat-tests/tests/*.rs` 逐文件执行 `cargo test --test <name> -- --list`（169 次 Cargo 进程）；`tools/verify.sh` 只发现单个 `statuses` 目标。
- 新入口（`tools/verify.sh` / `tools/verify_t04.sh`）：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、**单次** `cargo test --workspace --locked -- --list`、单次 `cargo test --workspace --locked`，再由 `tools/reconcile_tests.py` 逐目标、逐测试名对账发现与执行结果（失败/忽略/遗漏返回非零）。`OPRS_TEST_DATABASE_T04` 从 `.data/fixture_database_url` 显式导出，缺库即显式失败。
- 实测计时（同一构建器、热缓存、同一夹具）：单次发现 **3.386 s**；旧逐目标循环 170 次 Cargo 调用 **75.017 s**（约 22 倍差距）。记录见 `evidence/T02/discovery-timing.txt`。

### 5.2 测试夹具去重

- 共享夹具 `crates/compat-tests/src/lib.rs`：数据库 URL 解析（`OPRS_TEST_DATABASE_T04` → `.data/fixture_database_url` → 容器回退）、录制目录（支持 `OPRS_COMPAT_REFERENCE_ROOT`）、默认 `WebConfig` 路由、用例加载、请求体/POST 支持、逐字节断言与录制一致性断言。
- 167 个既有测试目标中 165 个迁移到共享夹具；其中 96 个原有严格 `Link` 缺失断言的目标通过 `assert_case_strict` 别名保留原断言强度，其余保留原宽松检查语义。`auth.rs`、`statuses.rs`、`login.rs`、`root_me.rs` 4 个自定义目标保持独立；新增 `actions_collection_select.rs` 直接复用共享夹具。

### 5.3 复验结果

- 测试发现：单次 `cargo test --workspace --locked -- --list` 列出 **188** 个套件、**362** 项测试（无跳过标记）。
- 执行与对账：`discovered_targets=172 discovered_tests=362 executed_targets=172 executed_tests=362 passed=362 failed=0 ignored=0`、`reconcile_ok`。
- fmt/clippy 通过；`cargo test --workspace --locked` 全工作区通过（9 个成员包，含 0 测试包）。
- 阶段证据：`cargo-verification.txt`、`discovery.txt`、`execution.txt`、`reconciliation.txt`、`discovery-timing.txt`、`acceptance.json`。
- 已知差异记录：会议子资源等部分上游成功响应不发送 `Link: </api/v3/openapi.json>` 头，而当前 Rust 统一附带；该差异属 T04 读取保真待办（原测试未断言该头缺失），不计入 T02 通过条件。
