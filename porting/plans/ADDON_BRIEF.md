# addon 单元移植须知（base / web 的模型与控制器单元）

你负责的单元在下面的表里。本文件是通用说明；任务消息只告诉你单元名。仓库根目录
`E:\Toys\ODOO\Odoo_20_rust`（Windows，cmd.exe）。Python 源码只读，在
`E:\Toys\ODOO\ODOO20_RAW\odoo-20.0+e.20261219\odoo`。

## 1. 开工前必读（按顺序）

1. `AGENTS.md`（硬性规则、状态文件与汇报格式）
2. `docs/UNIT_WORKFLOW.md`（工作方式、代码要求、跨单元规则、完成标准）
3. `docs/PORTING_GUIDE.md`（Python → Rust 的对应写法）
4. `docs/ARCHITECTURE.md`
5. `docs/ORM_DESIGN.md`——**全部读完**。重点：第 4 节 `ModelDef`、第 5 节调用约定与
   `method!`、第 6 节 Records API、第 7 节 Environment/Transaction、第 8 节字段、第 9 节
   重算与触发、第 11 节惯用法表、**第 13 节「移植一个 addon 模型文件」**（带完整示例和映射表）。
   控制器单元再读 `docs/HTTP_DESIGN.md`（全部）与 `porting/status/http-core.md`。
6. 现成的 ORM 代码（只读，照它的风格写，也是你能调用的 API）：`crates/core/odoo-orm/src/`
   下的 `models.rs`、`models_recordset.rs`、`models_misc.rs`（看 `method!` 函数、`Method::new(..)`
   的装饰器登记、测试怎么用 `Registry::init` + `Environment::detached` 造无数据库夹具）、
   `fields.rs` + `fields_*.rs`（`FieldDef` 的构造器与参数）、`records.rs`、`environments.rs`。
7. 列 Python 符号的工具：`python -I porting\scripts\symbols.py "<python根>" [--methods] <相对路径…>`
   ——先对你负责的每个 Python 文件跑一遍，拿到类/方法/行号清单，再动手。

## 2. 文件与边界

- 一个单元 = **一个 Rust 文件**：模型单元是 `crates/addons/<addon>/src/models/<file>.rs`，
  控制器单元是 `crates/addons/<addon>/src/controllers/<file>.rs`，tools 单元是
  `crates/addons/<addon>/src/tools/<file>.rs`（写法见 4b；`<file>` 见表）。文件超过约
  1500 行时按主题拆子模块目录（`src/models/<file>/…`），入口文件不变，子文件只能放在该目录里。
- 聚合器 `src/models.rs` / `src/controllers.rs` / `src/tools.rs`（集成者维护）已经写了 `pub mod <file>;` 并调用
  `<file>::defs()`（tools 单元没有 `defs()`）：**不要改聚合器、lib.rs、Cargo.toml**。缺依赖时在汇报里说，由集成者加。
  crate 的依赖表里已经有（都来自 `[workspace.dependencies]`）：`serde_json`、`chrono`（Python 的
  `datetime` / `date`）、`regex`（`re`）、`unicode-normalization`（`unicodedata.normalize`）、
  `sha2`（`hashlib` 的 sha256/sha512）、`zip`（web：`zipfile`）、`mime_guess`（web：`mimetypes.guess_type`）、
  `glob = "0.3"`（base：`glob.glob`）、`odoo-http`（base：`odoo.http` 的 `Stream`/`Request`/`Response` 等，
  单元工程里是 http 垫片：http-core + `Route`/`Dispatcher`/`Session` 契约 + `routing_map` 转换器 + `geoip`）、
  `odoo-tools`（`base64`/哈希/图片/XML/邮件等封装，见 `odoo_tools::…`）——直接用，不要为此写 `todo!()`。
  其它第三方库（写明 Python 模块名和用途）在汇报里列出。
- 单元文件在自己的单元工程里是**根级模块**：不要用 `super::` / `crate::` 引用别的东西
  （ORM/HTTP 类型一律走 `odoo_orm::…` / `odoo_http::…`）。
- 只创建/修改你的单元文件（及其子目录）和状态文件 `porting/status/<unit>.md`。

## 3. 模型单元的写法

严格按 `docs/ORM_DESIGN.md` 第 13 节：

- 每个 Python 类（`models.Model` / `AbstractModel` / `TransientModel`，含 `_inherit` 扩展）→
  一个零大小结构体 + `impl ModelDef for X`（`module()`、`meta()`、`fields()`、`methods()`）。
- 方法用 `method!` 写成自由函数：签名
  `async fn name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx) -> OdooResult<Ret>`；
  Python 的位置参数/关键字参数用 `Params` 绑定；`super()` → `cx.call_super(recs, args, kwargs)`；
  装饰器用 `Method::new("name", f).model()` / `.readonly()` / `.depends(&[..])` / `.constrains(&[..])`
  / `.onchange(&[..])` / `.ormcache("cache", &[..])` / `.ondelete(..)` / `.autovacuum()` / `.create_multi()` …。
- 字段用 `FieldDef::<type>("name").<参数>()`；Python 在导入期计算的属性写成计算结果。
  没有对应构造器的字段类型**不要发明**：留空并在状态文件「Not ported」列出。
- `self.env['other.model'].method(..)` → `recs.model("other.model").call("method", &args, &kwargs).await?`；
  `self.env.ref(..)`、`self.env.user`、`self.env.company`、`self.env.context.get(..)`、`self.env.cr`
  按 ORM_DESIGN 第 6、7、11 节（以垫片里的实际签名为准）。
- `_()` / 翻译调用 → 直接写英文字符串；`_logger` → `log::` 宏，target 用 Python 的 logger 名。
- `UserError` / `AccessError` / `ValidationError` / `MissingError` → `OdooError::user / access / validation / missing`。
- `pub fn defs() -> Vec<Arc<dyn ModelDef>>`：按 Python 文件里的顺序列出本文件的**全部**类。
- 一个 Python 类被拆到两个单元时（表里标「第 1 部分 / 第 2 部分」）：第 1 部分写定义类的
  `ModelDef`（`ModelMeta::new(name)` + 字段 + 属于它的方法）；第 2 部分写一个**纯扩展**
  `ModelMeta::extending(&[name])`，只登记属于自己的那些方法。方法归属以方法 `def` 所在行号为准。
- 做不到的地方写 `todo!("TODO(port): <python文件>:<行号> <一句话原因或 (unit <单元>)>")`，
  并记进状态文件。常见归属：别的 addon 单元（`(unit base-ir-ui-view)` 等）、
  QWeb 渲染（`until the ir.qweb engine exists`）、`odoo.modules.*`（`(unit modules-loading)` …）、
  第三方库（写明库名）。

## 4. 控制器单元的写法（web）

按 `docs/HTTP_DESIGN.md` 第 3 节和 `porting/status/http-core.md`：

- 每个 `@route` 方法 → 一个处理函数 `async fn name(req: &Request, args: RouteArgs) -> OdooResult<Response>`
  （`args.kwargs` = Python 的 `**kw`，`args.path` = 路径参数；缺必填参数按 `TypeError` 语义返回错误）
  + 一条 `Route`：
  ```rust
  let handler: odoo_http::routing_map::Handler = Arc::new(|req, args| Box::pin(async move { name(req, args).await }));
  Route { path: "/web/…", methods: &["POST"], type_: RouteType::JsonRpc, auth: Auth::User, csrf: None,
          readonly: Readonly::Fixed(false), save_session: None, cors: None, routing: IndexMap::new(), handler }
  ```
  `@route(type='json')` → `RouteType::JsonRpc`，`auth` → `Auth::None/Public/User/Bearer`，其余参数进 `routing`。
- `pub fn defs() -> Vec<Route>` 按文件顺序、方法顺序列出全部路由。`type='json'` 的处理函数用
  `req.make_json_response(..)` 返回数据（信封由分发器负责）。
- 模型调用一律动态：`req.env()?.model("…").call(..)`。`request` 全局 → `odoo_http::root::request()`。
- 别的单元的控制器辅助函数（`controllers/utils.py` 属 `web-ctl-session`）→ `todo!("… (unit web-ctl-session)")`。

## 4b. tools 单元的写法（`<addon>/tools/*.py`）

tools 单元是**纯 Python 模块**（没有模型类，也没有路由）：一个 Python 文件 = 一个单元 =
`crates/addons/<addon>/src/tools/<file>.rs`，聚合器是 `src/tools.rs`（只声明 `pub mod <file>;`），
**不需要 `defs()`**。

- 类 → 同名 `pub struct` + `impl`（方法名、参数名、顺序与 Python 一致；嵌套类如 `Store.LazyValue`
  也是独立的 struct）；模块级函数 → 同名自由函数；装饰器 → 包装函数或字段上的标志；
  `dataclass` / typing 类 → 对应 struct。对外可用的项都 `pub`。
- 需要 `env` / recordset 的函数照常收 `&Environment` / `&Records`（`odoo_orm`），模型方法一律动态
  调用（`recs.call(..)` / `recs.model(..).call(..)`）；不静态引用别的单元，缺的东西写
  `todo!("TODO(port): <python文件>:<行号> … (unit <单元>)")`。
- 测试与交付同 §6、§7；文件超过约 1500 行时同样拆子模块目录 `src/tools/<file>/…`。

## 5. 你的单元工程里有什么

- 验证命令（仓库根目录）：`u.cmd <unit> check`、`u.cmd <unit> test`。**不要用 `c.cmd`**，
  不要运行 `porting\scripts\make_unit_crates.cmd`，不要 git 操作，不要 `cargo clean` / `--workspace`。
- 单元工程以垫片（shim）形式提供 `odoo_orm`（已提交 ORM 的快照 + prelude；控制器单元另有
  `odoo_http`：http-core + 路由/分发器/会话的契约类型）。只读使用，不要修改 odoo-orm / odoo-http。
  垫片里的 API 是已提交的状态：如果某个 ORM 方法在垫片里还不存在（例如第二波才有的
  `search` / `create` / `read_group`），调用处写 `todo!("TODO(port): <python文件>:<行号> uses <方法> (unit <ORM 单元>)")`
  （单元名：orm-crud / orm-read / orm-search / orm-access / orm-registry），并在汇报里列出——
  集成者在 ORM 提交后会替换它们。**不要自己另写一份 ORM 方法，也不要用假的桩。**
- 真实的 `odoo`（`odoo::prelude::*`、`odoo::config`、`odoo::sql_db`、`odoo::release`…）和
  `odoo-tools` crate（`odoo_tools::…`：safe_eval、sql、misc、date_utils、mail、image、xml_utils、i18n…）。
- base 的模型之间互相调用一律动态（`recs.model("ir.model.data").call(..)`），不需要静态依赖。
- 任务说明你的单元**建立在（built on）**同 crate 的兄弟文件上时（计划里的 `built_on`，例如 mail
  的控制器单元建立在 `tools/discuss` 上），这些文件已经按真实路径编进了你的单元工程
  （`porting/tmp/units/<unit>/deps/local/`：lead 生成工程时已提交文件的快照，只读）：直接
  `use crate::tools::discuss::Store;` 这样用，不要为它们写 `todo!()`，也不要改它们。
  集成后路径不变。快照停留在生成时的状态：需要更新的状态就在汇报里告诉 lead。

## 6. 测试

- 把 Python 文件里的 doctest、以及 `odoo/addons/base/tests/test_*.py`、`odoo/addons/web/tests/…`
  中**不依赖 PostgreSQL**的用例转成 `#[test]` / `#[tokio::test]`（期望值以 Python 源码/测试为准，
  不要自己编造）。纯逻辑必须有测试：解析、校验、SQL/域构造、名称计算、状态机、常量表。
- 需要模型夹具时照 `crates/core/odoo-orm/src/models_recordset.rs` 的测试：`Registry::init(..)` +
  注册 `ModelClass` + `Environment::detached(..)`。需要数据库的用例写成
  `#[ignore = "needs PostgreSQL"]`（保留代码）或在状态文件里列为未移植。
- 夹具里的代码要经过 savepoint / flush / commit 这些路径时（它们需要「打开的」游标），用
  `odoo::sql_db::Cursor::null(dbname)` 造环境：`Environment::new(Cursor::null("test_db"), SUPERUSER_ID,
  Object::new(), true, registry)`——它没有连接，但每条语句都成功、查询不返回行（`Cursor::detached`
  是「已关闭」的游标，执行会报 "Cursor already closed"）。这样测的是控制流，不是 SQL。
- 每写完一部分就跑 `u.cmd <unit> check`；交付前 `u.cmd <unit> test` 全部通过、零错误零警告。

## 7. 交付

状态文件 `porting/status/<unit>.md`（格式见 AGENTS.md：Ported / Not ported / Dropped /
Deviations / Dependencies added / For the integrator），然后给出简短中文汇报：
做了什么、哪些是 `todo!()` 及原因、验证命令与结果、集成者要做的事。不要中途停下来问是否继续。

## 8. 单元表

`odoo/addons/base`（crate `crates/addons/base`，文件都在 `src/models/` 或 `src/wizard/` 下）

| 单元 | 文件 | Python 内容 |
|---|---|---|
| base-ir-model | models/ir_model.rs | `base/models/ir_model.py` L54–566（模块级辅助函数、`Base`、`Unknown`、`IrModel`）、L1651–1733（`IrModelInherit`）、L2087–2300（`IrModelConstraint`、`IrModelRelation`） |
| base-ir-model-fields | models/ir_model_fields.rs | `ir_model.py` L579–1648（`IrModelFields`）、L1736–2084（`IrModelFieldsSelection`） |
| base-ir-model-data | models/ir_model_data.rs | `ir_model.py` L2303–2823（`IrModelData`）；`ir_config_parameter.py`；`ir_default.py`；`decimal_precision.py` |
| base-ir-fields | models/ir_fields.rs | `ir_fields.py`（全部） |
| base-ir-misc | models/ir_misc.rs | `ir_sequence.py`、`ir_exports.py`、`ir_filters.py`、`ir_ui_menu.py`、`ir_demo.py`、`ir_demo_failure.py`、`ir_logging.py`、`ir_autovacuum.py` |
| base-ir-ui-view | models/ir_ui_view.rs | `ir_ui_view.py` L67–1459（`IrUiViewCustom`、`get_view_arch_from_file`、`IrUiView` 第 1 部分：字段 + `def` 在 L146–1459 的方法） |
| base-ir-ui-view-2 | models/ir_ui_view_2.rs | `ir_ui_view.py` L1460–2807（`IrUiView` 第 2 部分：`def` 在此范围的方法；`ResetViewArchWizard`） |
| base-ir-ui-view-base | models/ir_ui_view_base.rs | `ir_ui_view.py` L2810–3699（`Base` 抽象扩展、`NameManager`） |
| base-ir-qweb | models/ir_qweb.rs | `ir_qweb.py` L1–1716（常量、`QWebError` 等辅助类、`IrQweb` 第 1 部分：`def` 在 L699–1716 的方法） |
| base-ir-qweb-2 | models/ir_qweb_2.rs | `ir_qweb.py` L1719–3122（`IrQweb` 第 2 部分） |
| base-ir-qweb-render | models/ir_qweb_render.rs | `ir_qweb.py` L3125–3216（`render`）；`ir_qweb_fields.py`（全部类） |
| base-ir-actions | models/ir_actions.rs | `ir_actions.py` L29–543（`IrActionsActions`…`IrActionsServerHistory`、`ServerActionWithWarningsError`）、L1401–1515（`IrActionsTodo`、`IrActionsClient`） |
| base-ir-actions-server | models/ir_actions_server.rs | `ir_actions.py` L546–1398（`IrActionsServer`） |
| base-ir-actions-report | models/ir_actions_report.rs | `ir_actions_report.py`、`report_paperformat.py`、`report_layout.py` |
| base-ir-attachment | models/ir_attachment.rs | `ir_attachment.py`（`IrAttachment`、`LocalBinaryFile`） |
| base-mixins | models/mixins.rs | `ir_binary.py`、`avatar_mixin.py`、`image_mixin.py`、`ir_embedded_actions.py`、`clearing_label.py`、`properties_base_definition.py`、`properties_base_definition_mixin.py`、`website.py`、`ir_asset.py` |
| base-ir-module | models/ir_module.rs | `ir_module.py`（全部类）；`wizard/base_module_update.py`、`wizard/base_module_upgrade.py`、`wizard/base_module_uninstall.py`；`report/report_base_report_irmodulereference.py` |
| base-ir-http | models/ir_http.rs | `ir_http.py`、`ir_profile.py`、`ir_profile_query.py`、`res_device.py` |
| base-res-partner | models/res_partner.rs | `res_partner.py` L132–1399（`FormatVatLabelMixin`、`FormatAddressMixin`、`ResPartnerCategory`、`ResPartner` 第 1 部分） |
| base-res-partner-2 | models/res_partner_2.rs | `res_partner.py` L1400–2492（`ResPartner` 第 2 部分、`ResPartnerIndustry`）；`res_partner_bank.py` |
| base-res-users | models/res_users.rs | `res_users.py` L43–1454（`CryptContext`、`check_identity`、`ResUsersLog`、`ResUsers` 第 1 部分） |
| base-res-users-2 | models/res_users_2.rs | `res_users.py` L1460–2000（`UsersMultiCompany`、`ResUsersIdentitycheck`、`ChangePassword*`、`ResUsersApikeys*`）；`res_users_settings.py`、`res_users_deletion.py` |
| base-ir-cron | models/ir_cron.rs | `ir_cron.py`（全部） |
| base-ir-mail-server | models/ir_mail_server.rs | `ir_mail_server.py`（全部） |
| base-assets | models/assetsbundle.rs | `assetsbundle.py`（全部类） |
| base-access | models/ir_access.rs + models/res_groups.rs | `ir_access.py`；`res_groups.py` + `res_groups_privilege.py`（两个文件，一个 `defs()` 各一份） |
| base-res-company | models/res_company.rs | `res_company.py`、`res_country.py` |
| base-res-currency | models/res_currency.rs | `res_currency.py`、`res_lang.py` |
| base-res-config | models/res_config.rs | `res_config.py`；`wizard/base_language_install.py`、`wizard/base_import_language.py`、`wizard/base_export_language.py`、`wizard/wizard_ir_model_menu_create.py` |
| base-partner-merge | wizard/partner_merge.rs | `wizard/base_partner_merge.py`（全部） |

`odoo/addons/web`（crate `crates/addons/web`）

| 单元 | 文件 | Python 内容 |
|---|---|---|
| web-base-1 | models/base.rs | `web/models/models.py` L36–1300（`UnlinkBlockedError`、`Base` 抽象扩展第 1 部分） |
| web-base-2 | models/base_2.rs | `web/models/models.py` L1300–2634（`Base` 第 2 部分、`ResCompany`、`RecordSnapshot`） |
| web-ir-http | models/ir_http.rs | `web/models/ir_http.py` |
| web-extensions | models/extensions.rs | `web/models/`：`ir_qweb_fields.py`、`base_document_layout.py`、`ir_attachment.py`、`ir_model.py`、`ir_ui_menu.py`、`ir_ui_view.py`、`res_partner.py`、`res_users.py`、`res_users_settings.py`、`res_users_settings_embedded_action.py`、`properties_base_definition.py`、`res_config_settings.py` |
| web-ctl-session | controllers/session.rs | `web/controllers/`：`utils.py`、`session.py`、`home.py`、`webmanifest.py` |
| web-ctl-database | controllers/database.rs | `database.py`、`json.py` |
| web-ctl-dataset | controllers/dataset.rs | `dataset.py`、`domain.py`、`model.py`、`action.py`、`view.py`、`vcard.py`、`profiling.py`、`pivot.py`、`report.py`、`webclient.py` |
| web-ctl-binary | controllers/binary.rs | `binary.py`、`export.py` |
