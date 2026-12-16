# 生产环境只读快照（T01 基线）

采集时间：2026-12-16（工作开始后与隔离验证结束后复核一致）。未读取或记录任何业务表内容，未修改生产容器。

| 容器 | 镜像（sha256） | RestartCount | 挂载（非敏感本地覆盖层与卷） |
| --- | --- | ---: | --- |
| openproject-web-1 | b7c033ec2140c86cb069713729d0f3e8dc4ad343cedde0441621f315a2b2b8d6 | 0 | OpenProject-Jira/public→/app/public/jira-theme；openproject_opdata→/var/openproject/assets；zz_jira_customization.rb；_common_head.html.erb |
| openproject-worker-1 | b7c033ec2140c86cb069713729d0f3e8dc4ad343cedde0441621f315a2b2b8d6 | 0 | openproject_opdata；zz_jira_customization.rb |
| openproject-cron-1 | b7c033ec2140c86cb069713729d0f3e8dc4ad343cedde0441621f315a2b2b8d6 | 0 | openproject_opdata；zz_jira_customization.rb |
| openproject-proxy-1 | 2ad10b523c2776d51930c2f2244233bca30d631764ee87d93a69cef8a1cfc8b3 | 0 | —（入口 8081，按用户约定保持） |
| openproject-db-1 | 89401cfe9b4f012aa50e4435c1d78e7e70aab0fe3d9bcd8ed4a32c0efb3883b1 | 0 | openproject_pgdata→/var/lib/postgresql |
| openproject-hocuspocus-1 | 408d869d65de726100331fdac9307f31e4fed8016dd1d79539d04acce563b644 | 0 | — |
| openproject-cache-1 | bb8bea16b4cd536df6d0953ee213ab00efcc9a054b3119992a7f57ba13aa91ff | 0 | — |
| openproject-autoheal-1 | willfarrell/autoheal:1.2.0 | —（监控器） | /var/run/docker.sock |

镜像版本核对：镜像内 `/app/PRODUCT_VERSION` = `v18.0.2`，`/app/RELEASE_DATE` = `2026-12-09T08:27:08Z`；`op-frontend` Git 标签 `v18.0.2`，提交 `c3bd360590c3dc5d07e7f460ee2d374d270abf37`。

所有 `openproject-*` 容器在隔离验证期间保持运行且未被重建。未对生产数据库执行备份之外的任何操作（本轮实际上只做了只读容器检查）。
