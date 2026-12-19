# T01 基线、隔离与清点

状态：**本地通过**（2026-12-19 复验；阶段范围 T01.1–T01.6，清单 `evidence/inventory/T01.csv` 6/6 通过）。

## 1. 范围与版本

- 参照基线：OpenProject v18.0.2，镜像 digest `sha256:b7c033ec2140c86cb069713729d0f3e8dc4ad343cedde0441621f315a2b2b8d6`，源码提交 `c3bd360590c3dc5d07e7f460ee2d374d270abf37`（`evidence/T01/version-manifest.json`）。
- 计划/执行文档位于 `D:/OpenProject/planning`，交付仓库为 `D:/电力/天网赛博坦/openproject-rs`。

## 2. 验收项与证据

| ID | 验收内容 | 证据 |
| --- | --- | --- |
| T01.1 | 版本、镜像、配置与定制差异固定 | `version-manifest.json`、`reference-compose.resolved.sanitized.yml`、`expected-differences.md`、`production-snapshot.md` |
| T01.2 | 生产/参照/Rust 三套隔离边界 | `isolation-check.md` |
| T01.3 | A/B 快照独立恢复与只读夹具账号 | `restore-verification.md` |
| T01.4 | 原版重复录制稳定 | `evidence/T02/reference/*_run1/2`、`evidence/T04/reference/*_run1/2`（一致性测试逐字节对账） |
| T01.5 | 上游基线与本地覆盖预期分离（许可边界） | `expected-differences.md` |
| T01.6 | 完整入口清单与归属、验证设计 | `entry-inventory.csv`（1481 条，未归属 0）、`entry-inventory-summary.json`、`entry-inventory.md` |

## 3. 环境与复跑

- 构建器：`oprs-builder:1.90`（rustc/cargo 1.90.0，含 wasm32-unknown-unknown、rustfmt、clippy、python3）。
- 参照端：`opref-db-1`（127.0.0.1:15432）、`opref-web-1`/`opref-proxy-1`（127.0.0.1:18081，可按需启停）。夹具快照 `ref_a.dump`/`ref_b.dump` 位于被忽略的 `.data/fixtures/`。
- 入口清单重建：
  `py -3 tools/reference/build_entry_inventory.py D:/OpenProject/reference/src crates/web/assets/openapi_v3.json evidence/T01/entry-inventory.csv evidence/T01/entry-inventory-summary.json`

## 4. 差异与未决

- 生产库备份/恢复与切换演练不在本阶段执行，归属 T08/G07。
- 本地 Jira 主题/解锁覆盖层不移植，仅登记差异；合法授权能力通过 `Entitlements` 开关实现。
