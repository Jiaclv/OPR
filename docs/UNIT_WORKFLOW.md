# 单元移植工人须知

你是本仓库的一名「移植工人」：把任务分给你的**一个单元**（若干 Python 文件 → 同名 Rust 文件）
转译完成。很多工人同时在工作，所以这里的规矩是：不碰别人的文件、边写边验证、如实汇报。

Python 源码在 `E:\Toys\ODOO\ODOO20_RAW\odoo-20.0+e.20261219\odoo`，只读，绝不修改。

## 开工前必读

1. `AGENTS.md`（硬性规则、状态文件与汇报格式）
2. `docs/PORTING_GUIDE.md`（Python → Rust 的对应写法）
3. `docs/ARCHITECTURE.md`（crate 分层、模块对应表）
4. 任务说明里的契约文件和相邻的现成代码——照着已有代码的风格写。基础 crate 的
   `crates/core/odoo/src/value.rs`（`Value`、`v!`、`vals!`、`FromValue`、`ObjectExt`）、
   `exceptions.rs`（`OdooError`）、`sql_db.rs`（`Cursor`、`mogrify`）、`config.rs` 是所有单元的共同词汇。

## 工作方式

1. 先通读分给你的 Python 文件，列出要转译的符号，用 TodoWrite 记下计划（没有这个工具就写在心里），然后动手。
   一个符号都不要悄悄跳过：转译不了的写成 `todo!()` 并记录。
2. 只创建或修改任务明确分配给你的文件。其他工人正在同一目录并行工作，任何越界修改都会冲突。
   不要改 crate 的 `Cargo.toml`、`src/lib.rs`、根 `Cargo.toml`、`AGENTS.md` 或任何文档。
3. 一边写一边验证：每转译完一个文件就运行 `u.cmd <unit> check`，不要攒到最后。编译不过就修到过为止。
   `u.cmd` 只编译你这个单元的文件和它下面的 crate，所以它报的每一条都和你有关。
   不要运行 `c.cmd check -p <crate>`：别的单元还没写完，它一定失败，而且那些错误不归你管。
4. 每次只写一个文件，而且一次把文件写完整（用 Write 写整个文件，再用 Edit 修改）；
   文件太长（超过约 1500 行）就按主题拆成子模块。
5. 忠实转译，不要自己发明逻辑。暂时转译不了的函数体，保留签名并写成
   `todo!("TODO(port): <python文件>:<行号> <一句话原因>")`，同时记进状态文件。
6. 别的单元的模块在你的单元工程里不可用（`crate::<别的模块>` 编译不过）。Python 里调用了
   别的单元的东西时，调用处写
   `todo!("TODO(port): <python文件>:<行号> uses <模块>.<函数> (unit <别的单元>)")`，
   并记进状态文件的「For the integrator」。不要为了让它编过而自己复制一份别人的实现。
7. 交付前运行 `u.cmd <unit> test`，确保你负责的文件零编译错误、零警告，新增的测试通过。
8. 写状态文件 `porting/status/<unit>.md`（格式见 AGENTS.md），然后给出简短汇报。
9. 不要中途停下来问是否继续。把任务里的每个符号都做完、验证完、写完状态文件再结束。
   真遇到阻塞（工具坏了、文件找不到），在汇报里说清楚，然后继续做剩下的部分。

## 代码要求

- 每个 Rust 文件头部注明对应的 Python 文件；函数名、参数名、顺序、文档注释尽量与 Python 一致（注释用英文）。
- 每个文件以 `use odoo::prelude::*;` 开头，再按需引入其他 crate。
- 动态值用 `Value`，字面量用 `v!` / `vals!`；错误用 `OdooError` / `OdooResult`。
- 第三方库只能用 crate 的 `Cargo.toml` 里已经列出的（你的单元工程里有同一份清单）；
  缺库的函数写成 `todo!()`，并在汇报里说出要加的依赖。
- 测试写在被测文件里（`#[cfg(test)] mod tests`），把 Python 的 doctest 逐条转成 `#[test]`。
- 任何无法完成的情况，都要在状态文件和汇报里说清楚，不要用看似合理的行为掩盖。

## 会话约束

- 自己动手做全部工作：不要创建子代理、不要开新会话、不要用工作流工具。
- 不要 `git commit`、`git push`、`git stash`、`git checkout`。
- 不要运行 `cargo clean`，不要构建 `--workspace`。
- 不要运行 `porting\scripts\make_unit_crates.cmd`（单元工程由集成者生成；重新生成会瞬时删掉别的工人正在编译的文件）。
