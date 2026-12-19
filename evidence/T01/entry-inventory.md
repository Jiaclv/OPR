# T01.6 入口清单

**2026-12-19 更新：完整入口清点已生成。** 数据源：原版参照源码 `D:/OpenProject/reference/src`（v18.0.2，提交 `c3bd360590c3dc5d07e7f460ee2d374d270abf37`）与公开规范 `crates/web/assets/openapi_v3.json`，生成脚本 `tools/reference/build_entry_inventory.py`（可复跑）。

## 1. 完整清单与汇总

- 明细：`evidence/T01/entry-inventory.csv`（1481 条，字段：id, entry_type, method, path_or_action, stage, module, source, verification_design, state）。
- 汇总：`evidence/T01/entry-inventory-summary.json`。
- 未归属条目：**0**（每条均填写主阶段、模块与验证设计）。

| 类别 | 数量 | 来源 |
| --- | ---: | --- |
| API 操作 | 349（262 路径；GET 201 / POST 86 / PATCH 31 / DELETE 31） | openapi_v3.json + reference lib/api/v3 |
| 页面路由 | 854 | config/routes.rb + 31 个模块 routes.rb |
| 特殊路由/协议/基础设施 | 49 + 5 | Rails routes、MCP、OAuth metadata 等 |
| 后台作业 | 134（app/workers 122 + cron 12） | reference/src/app/workers、cronjobs.rb |
| 邮件 | 15 | app/mailers |
| Rake 命令 | 41 个任务文件 | lib/tasks |
| 模块登记 | 34/34 | modules/* |
| **合计** | **1481** | 未归属 0 |

按主阶段：T02 11、T03 96、T04 167、T05 121、T06 185、T07 855、T08 41、T09 1、T10 4。模块行按 COVERAGE 主任务归属（如 auth_* 归 T03、meeting/costs 归 T05、storages/webhooks 归 T06）。

## 2. 历史基线记录（保留）

- 2026-12-16 初始清点：modules 34、核心 API v3 一级目录 54、核心 *_api.rb 128、模块 *_api.rb 78、状态表 14 行、首批已录制 `GET /api/v3/statuses` 与 `GET /api/v3/statuses/{id}`（A/B 各 26 用例、/opref 前缀 7 用例）。
- 编号 API-001/002 对应 T02 的 S01–S08 录制证据 `evidence/T02/`。
