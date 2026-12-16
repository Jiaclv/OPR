# T01 隔离与配置核对

日期：2026-12-16。比较对象是生产部署（`D:\OpenProject\openproject`，仍独占 8081 正式流量）与隔离参照端 `opref`、Rust 侧 `oprust`/临时实测容器。

## 1. 三套环境边界

| 项目 | 生产 | 参照端 opref | Rust 侧 |
| --- | --- | --- | --- |
| Compose 项目名 | `openproject` | `opref` | `oprust`（设计）；T02 实测用一次性 `oprs-web-live-*` 容器 |
| 入口端口 | `0.0.0.0:8081`（按用户约定保持 8081） | `127.0.0.1:18081` | `127.0.0.1:18082`（仅回环） |
| 数据库 | 卷 `openproject_pgdata` | 卷 `opref_pgdata`，`127.0.0.1:15432` | `oprust_pgdata`；T02 夹具库 `oprs_fixture_a/b` |
| 网络 | `openproject_frontend/backend` | `opref_frontend/backend` | `oprust_backend`；实测加入 `opref_backend` 只访问夹具库 |
| 凭据 | 生产 .env（不复制进证据） | 新生成测试凭据，保存在被 .gitignore 排除的 `deploy/reference/.env` | 夹具只读角色 `rust_reader`（`default_transaction_read_only=on`） |
| 镜像 | `openproject/openproject:18-slim` 等本机镜像 | 固定 digest；代理单独构建为 `opref-proxy:18.0.2`（不覆盖 `openproject/proxy` 标签） | 构建器 `oprs-builder:1.90`；应用镜像 `oprust-web:dev`（Dockerfile 已定义，T08 完成发布镜像） |
| 重启策略/监控 | `unless-stopped` + autoheal 挂载 Docker socket | 全部 `restart: "no"`，无 autoheal、无 Docker socket | `restart: "no"`，无 Docker socket、无 autoheal |
| 外发 | 生产配置 | `OPENPROJECT_EMAIL__DELIVERY__METHOD=sendmail`，未配置 IMAP/SMTP 外发；未启动 worker/cron/hocuspocus | 当前仅数据库访问；后续外部请求只允许模拟服务 |
| 本地解锁覆盖层 | 挂载 `OpenProject-Jira` 的 VIP 解锁/主题覆盖 | **未挂载**，纯上游 v18.0.2 行为 | **不移植**许可绕过；仅合法授权开关 |

- 展开后的参照端配置已脱敏保存为 `reference-compose.resolved.sanitized.yml`（检查无生产/测试密钥泄漏）。
- 参照端运行仅包含 `db/cache/seeder/web/proxy`，为节省本机内存未启动 worker/cron/hocuspocus；涉及作业/协作的隔离验证在 T06/T09 再启动对应独立服务。
- 参照端在完成 A/B 与 `/opref` 前缀录制后已停止 `web/proxy`，测试用 `oprs-web-live-*` 容器已删除，`cache` 已停止，`db` 在无测试时也会停止；卷与夹具保留以便按需重启。

## 2. 生产快照前后核对

见 `production-snapshot.md`。2026-12-16 工作开始与基线采集后两次检查：生产 8 个容器镜像 ID、挂载、RestartCount 均未变化，RestartCount 全为 0，未触发任何重建或写入。生产 Web 仍为 healthy。

## 3. 参照端复核

- 匿名请求 `GET http://localhost:18081/api/v3/statuses` 返回 401 HAL 错误，`Content-Type: application/hal+json; charset=utf-8`，与计划审查记录一致。
- 生产数据库未执行任何写入；夹具数据只写入隔离卷 `opref_pgdata`。
- 参照端备份/恢复：两个 `pg_dump -Fc` 快照（A/B）分别恢复到独立数据库并只读查询验证，见 `restore-verification.md`。
