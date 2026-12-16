# T01 备份与恢复验证（参照端与夹具）

## 1. 备份快照

隔离参照库 `openproject` 在 `opref-db-1` 内用 PostgreSQL 18 自带 `pg_dump -Fc` 生成：

| 快照 | 数据集 | 字节数 | SHA-256 | 本地位置（.gitignore） |
| --- | --- | ---: | --- | --- |
| ref_a.dump | 状态 A（位置与 ID 乱序、有无颜色、关闭、默认、DB 只读、排除合计、NULL 位置） | 1,043,823 | `7D79C14EEF8D01C28051644F47E4482485615E4BEF507BE49FFA522D70465FD9` | `.data/fixtures/ref_a.dump` |
| ref_b.dump | 状态 B（在 A 上改名/换位/改色/改完成比例） | 1,043,844 | `18AACF87B7DE158B50EA77A7E75C32DEEDB1351327D8DFABE6A713A63E32571A` | `.data/fixtures/ref_b.dump` |

## 2. 独立恢复核对

- 新建独立数据库（`oprs_fixture_a`、`oprs_fixture_b`）并用 `pg_restore --no-owner --exit-on-error` 恢复；不依赖 Rails 进程运行。
- 恢复校验库 `oprs_verify_restore_a` 实测：261 张 public 基表，statuses=14、users=8、members=5、member_roles=5、work_packages=39，statuses_checksum=`759ce04adbec40b9064ae3124c898dc8`（验证后已删除临时校验库）。
- 读取账号 `rust_reader`：仅 SELECT 权限，且角色默认 `default_transaction_read_only=on`；尝试 INSERT 被数据库拒绝（`cannot execute INSERT in a read-only transaction`）。Rust 兼容测试全程只读连接夹具库。
- 参照端 Web/代理录制完成后已停止，Rust 测试与独立实测在参照断开时仍通过。

## 3. 未决

- 生产库未做备份/恢复演练（T01 阶段禁止改动生产；正式窗口前在 T08/G07 对等副本执行）。
- 附件卷、协作文档与作业队列的备份恢复归属 T06/T08，当前尚未演练。
