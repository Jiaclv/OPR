# T01.5 两套预期：上游基线 vs 本地覆盖

## 1. 上游基线（Rust 对照的默认预期）

- 版本：OpenProject v18.0.2（提交 `c3bd360590c3dc5d07e7f460ee2d374d270abf37`），镜像 digest `sha256:b7c033ec...`。
- 未加载任何本地初始化器或私有功能覆盖层；无 EnterpriseToken 授权。
- 记录的预期全部来自该基线的隔离参照实例 `opref`。
- 合法授权边界：`Status#is_readonly` 等企业授权能力在无有效许可时返回 false；Rust 保留 `Entitlements` 开关，仅在具备合法授权时启用对应行为，不实现许可绕过。

## 2. 本地运行定制（单独登记，待确认是否保留）

来源 `D:\电力\天网赛博坦\OpenProject-Jira` 与 `D:\OpenProject\openproject\docker-compose.override.yml`：

| 本地差异 | 作用 | 处理结论 |
| --- | --- | --- |
| `zz_jira_customization.rb`：30 项 VIP/企业功能白名单解锁、付费文案过滤 | 绕过 EnterpriseToken 授权检查解锁团队规划/分享/自定义字段等 | **不纳入 Rust 基线**（许可边界；用户此前也已被告知需官方试用 token 或社区版替代）。企业功能在 Rust 中按合法授权开关实现，未授权时保持上游行为。 |
| `_common_head.html.erb` + `jira-theme.css/js` | Jira 风格主题、甘特/团队规划样式、DOM 增强 | 属于已确认的本地 UI 外观定制；迁移到 Rust/Wasm 时在 T10 决定保留项并做浏览器回归，当前尚未移植。 |
| `OPENPROJECT_FEATURE_SEMANTIC_SEARCH_ACTIVE=true` | 打开工作包语义搜索开关（需另配 embedding LLM 才生效） | 本地功能开关，T06/T04 评估；未配置模型前不影响基线接口。 |
| `.env` `PORT=0.0.0.0:8081`、`OPENPROJECT_HOST__NAME=10.1.228.9:8081` | 局域网入口地址与端口 | 正式切换时 Rust 必须保持同一入口端口 8081 与主机名；隔离环境使用 18081/18082 仅为不碰生产。 |

## 3. S05/S06 两套预期边界

- 上游基线已录制并验证：share-only 用户可见集合为空、详情 404（两层权限）；DB `is_readonly=true` 在无授权时输出 false。
- 具备合法 `readonly_work_packages` 授权时的只读透传行为仅在 Rust 单测中用 `Entitlements` 验证，**尚未在合法授权的原版实例上复核**，在引入有效授权前保持“待验证”，不计入已通过的原版对照。
