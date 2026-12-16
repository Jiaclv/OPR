# OpenProject 18.0.2 → Rust 全量迁移工程

本目录是按 `D:\OpenProject\PLAN.md` 执行的一次性全量迁移 Rust 工作区，位置按用户要求放在 `D:\电力\天网赛博坦\openproject-rs`。

> 当前只完成 T01 基线与 T02 Rust 工程/对照测试方法。没有交付候选包，没有切换任何正式流量，G01–G08 仍未通过。

## 目录

- `crates/domain`：纯业务规则（状态实体、错误语义、授权用户谓词、功能授权标志、本地化错误文案）。
- `crates/application`：用例与仓储端口（`StatusService`）。
- `crates/store`：与 v18.0.2 PostgreSQL 结构兼容的 SQLx 查询（状态可见范围、项目/工作包两层权限）。
- `crates/web`：Axum API v3 兼容层（HAL+JSON、错误体、响应头、URL 根前缀、语言选择），二进制名 `oprs-web`。
- `crates/jobs`、`crates/cli`、`crates/collab`、`crates/ui`：后续任务（T06/T08/T09/T10）成员包骨架。
- `crates/compat-tests`：独立兼容测试成员包，`tests/statuses.rs` 覆盖 S01–S08。
- `deploy/reference`：隔离参照环境 `opref`（v18.0.2，端口 18081/15432，独立卷/网络/凭据，无 Docker socket、无 autoheal）。
- `deploy/rust`：Rust 侧独立 Compose 设计 `oprust`（端口 18082，独立数据库卷）。
- `evidence/T01`、`evidence/T02`：基线清单、隔离检查、原版录制与 Rust 验证证据。
- `tools/`：Docker 化 Cargo 构建器（Rust 1.90）、验证脚本、参照夹具录制脚本。

## 构建与验证

宿主机没有 Rust 工具链；构建在固定摘要的 `oprs-builder:1.90` 容器中执行（`rust:1.90-slim-bookworm@sha256:64232e65...`，含 rustfmt/clippy/wasm32 目标）：

```powershell
# 首次构建构建器镜像
docker build -t oprs-builder:1.90 tools/builder
# 参照夹具数据库需在运行（opref-db-1，夹具库 oprs_fixture_a / oprs_fixture_b）
docker start opref-db-1
docker run --rm --network opref_backend -v "${PWD}:/work" -v oprs-cargo:/usr/local/cargo -v oprs-target:/work/target -w /work oprs-builder:1.90 sh /work/tools/verify.sh
docker stop opref-db-1
```

验证输出写入 `evidence/T02/cargo-verification.txt`。兼容测试逐字节比对原版录制 JSON、核心响应头，并直连只读夹具库；缺失数据库或连接失败会失败而不是跳过。

## 迁移约束提醒

- 原版录制来自未加载 `OpenProject-Jira` 私有解锁覆盖层的上游 v18.0.2。企业版功能按合法授权边界保留，不移植绕过许可的覆盖代码。
- 正式切换必须等 G01–G08 全部通过后在维护窗口一次完成；不得用本目录中的隔离验证结果安排生产切换。
