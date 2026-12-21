# base-res-currency
- Crate: odoo_addon_base — `crates/addons/base/src/models/res_currency.rs`（+ 子目录 `res_currency/`）
- Source: `addons/base/models/res_currency.py`, `addons/base/models/res_lang.py`
- Status: partial（`todo!()` 见下；其余符号全部移植并有测试）

## Ported
- res_currency.rs（入口文件）：
  - `ResCurrency`（res.currency）：全部 16 个字段、2 条 `models.Constraint`（unique_name / rounding_gt_zero）、全部 21 个方法
    （create/unlink/write、_toggle_group_multi_currency、_activate/_deactivate_group_multi_currency、
    _check_company_currency_stays_active、_current_rate_sql、_get_rates、两个 compute、amount_to_text、format、
    round、compare_amounts、is_zero、get_all_currencies（ormcache stable）、_get_conversion_rate、_convert、
    _select_companies_rates）+ `models_cached::cached_model_methods()`（CachedModel 继承方法）。
  - `ResCurrencyRate`（res.currency.rate）：全部 7 个字段（含 `_default_name` = fields.Date.context_today、
    `_default_company_id` = env.company.root_id）、`_currency_rate_check` 约束、全部 15 个方法
    （_check_company_domain = models.check_company_domain_parent_of、_sanitize_vals、write/create、
    _invalidate_rates（ondelete false）、_get_latest_rate、_get_last_rates_for_companies、
    company_rate / inverse_company_rate / company_currency_id 的 compute 与 inverse、_onchange_rate_warning、
    _check_company_id、_search_display_name 日期解析）。
  - 每个跨对象方法都带类型化入口：`get_rates`、`current_rate_sql`、`get_conversion_rate`、`get_latest_rate`、
    `get_last_rates_for_companies`、`select_companies_rates`、`sanitize_vals`（SQL/Query/recordset 不能走 Value）。
  - `defs()`：按 Python 文件顺序列出 ResCurrency、ResCurrencyRate、ResLang，并注册两个 `CachedSpec`
    （_cached_data_domain/_cached_data_fields 的移植，res_currency.py:58-62、res_lang.py:88-92）。
- res_currency/res_lang.rs：
  - `LangData`（get/len/iter/contains/bool(id)/eq(id)，dummy_like，default_en_us）、`LangDataDict`
    （缺失键回退 dummy，键用 Value 的 canonical JSON）。
  - `ResLang`（res.lang）：全部 13 个字段（date_format 的 selection= 方法、decimal_point/thousands_sep 的
    trim=False、flag_image/flag_image_url）、3 条 unique 约束、全部 23 个方法（_get_date_format_selection、
    flag_image_url compute、_check_active、_check_format、_onchange_format、_register_hook、_activate_lang、
    _activate_and_install_lang、_create_lang（todo，见下）、install_lang、_get_active_langs、_get_data、
    _lang_get、_get_code、get_installed、_get_active_by（ormcache stable, key field）、action_unarchive
    （super 绑定到过滤子集）、create（url_code 默认）、write（改码保护/停用检查/url_code 缩短）、
    _unlink_except_default_lang（ondelete true）、format（委托 odoo_tools::misc::lang_format）、
    action_activate_langs）+ cached_model_methods()。
  - 模块级函数：`split`（Python doctest 全部转为测试）、`intersperse`（test_res_lang.py::test_00_intersperse
    全部断言转为测试）、`intersperse_pat`。
  - 纯辅助：`fix_xa0`、`fix_datetime_format`（DATETIME_FORMATS_MAP 映射）、`fix_grouping`、
    `disallowed_datetime_patterns`（去掉 %y）、`has_disallowed_pattern`、`date_format_selection`。
  - `tools.get_lang` 替身：`lang_data_for_env` / `lang_info_for_env` / `lang_data_to_info` /
    `lang_info_of_record`（供本单元 res_currency.rs 的 format/amount_to_text/_search_display_name 使用）。
- 测试 14 个，全部通过：split doctests、intersperse（test_res_lang.py 无数据库用例）、
  decimal_places_of_rounding、round/compare_amounts/is_zero（docstring 例子，经缓存种子的无数据库
  recordset）、_get_conversion_rate 同币种 → 1、_convert 零金额 → 0.0、CachedSpec 注册、rates 值往返、
  date_format_selection、fix_datetime_format、fix_xa0/fix_grouping、disallowed patterns、LangData、
  LangDataDict。

## Not ported (todo!() in code)
- `_num2words_plain_cardinal` — 需要 num2words Python 库，workspace 依赖无 Rust 等价物（res_currency.py:22）
- `_num2words_currency_amount` — 同上（res_currency.py:32）；`amount_to_text` 保留完整结构（小数拆分、
  is_zero 判断、双语句子拼装），词生成最终走这两个 todo！帮助函数
- `ResLang._create_lang` — 依赖 Python `locale` 模块（setlocale/nl_langinfo/localeconv）和
  tools.translate.get_iso_codes/get_locales/resetlocale（odoo-tools 未移植）（res_lang.py:223）；
  其纯后处理 fix_xa0/fix_datetime_format/fix_grouping 已移植并测试

## Not ported（无法表达，未写代码）
- `ResCurrencyRate._unique_name_per_day` / `_reversed_unique_name_per_day`（models.UniqueIndex）—
  `ModelMeta` 只有 `sql_constraints`，registry 的 `collect_table_objects` 只消费 SqlConstraint，
  没有 index 槽位（`table_objects::TableObject::unique_index` 存在但接不上）→ 需 ORM 侧支持
- `ResCurrency._rec_names_search`、`ResCurrency._explanation`、`ResLang._allow_sudo_commands` —
  `ModelMeta` 无对应字段（models.rs 文档说明这些属性由使用它们的单元读取）

## Dropped (no Rust equivalent needed)
- `LangData.__hash__` — 移植中从不作 dict key（`__eq__` 按 id 保留）
- `LangData.__getattr__`（属性式访问）— 改为 `LangData::get()`；`Mapping` 协议改为普通方法
- `copy=mark_as_copy('name')` — copy-callable 不能过 `FieldDef.copy(bool)`，写成 `copy(true)`，
  " (copy)" 后缀/翻译复制语义丢失
- Python 的 `_cached_data_domain/_cached_data_fields` 类属性 → `models_cached::set_cached_spec` 注册（等价）

## Deviations from the Python behaviour
- `get_all_currencies` 返回的 dict 以 id 的字符串为键（JSON 对象键），Python 是 int 键的 frozendict
- `tools.get_lang` 的回退链（context lang → user lang → company partner lang → en_US/第一个已装语言）
  简化为 context lang → en_US 记录 → 内置 en_US 数据（odoo_tools::get_lang 本身是 todo 调用点）
- `_compute_current_rate` 的 context `date` 归一化为 NaiveDate（Python 原样保留字符串/日期并直接进 SQL）
- 跨模型的 recordset 参数按 RPC 约定传 id 列表：`_apply_group`/`_remove_group`、`_get_conversion_rate`、
  `_get_rates`、`_get_last_rates_for_companies`、`_convert` 的 to_currency/company
- `_current_rate_sql` 注册形态的 `table` 参数用本模型新表（TableSQL 不能进 Value）；类型化
  `current_rate_sql(recs, table, currency_field)` 才是 Python 语义（调用者传自己的表）
- `fix_grouping` 直接对照 grouping 字段 selection 的两个值（Python 从 `self._fields['grouping']` 读，
  selection 定义在同一文件）
- `split`/`intersperse` 在本模块是 pub API（odoo_tools::misc::lang 里另有私有同逻辑副本供 lang_format 用）
- LangDataDict 键用 Value 的 canonical JSON 字符串（Value 无 Hash/Eq），与 `Records::grouped` 一致
- 单元 crate 没有 tokio dev-dep：异步测试用本地 `block_on` 忙等驱动（等待的 future 不会 Pending）；
  真 crate 可换 `#[tokio::test]`

## Dependencies added
- 无（全部来自单元 crate 既有依赖：odoo、odoo-tools、odoo-orm、chrono、regex）

## For the integrator
- res_lang.py 的移植在 `models/res_currency/res_lang.rs`；入口文件用显式
  `#[path = "res_currency/res_lang.rs"] pub mod res_lang;` —— 单元 crate 用 `#[path]` 包含
  res_currency.rs 时，子模块的隐式目录解析不同（它会在 models/ 下找），显式 path 在两种布局下都正确。
  聚合器无需改动，仍调用 `res_currency::defs()`（其中已含 ResLang）。
- 两条 UniqueIndex 需 ORM 侧给 ModelDef/ModelMeta 增加索引表达后补上。
- res.users（unit base-res-users）的 `_apply_group`/`_remove_group` 应接受 id 列表参数；
  `_get_company_ids` 返回 id 列表（本单元按此调用）。
- 运行时依赖：`_get_rates`/`_compute_current_rate` 走 ORM `_search`（orm-search）与 Query 的
  LEFT JOIN LATERAL；`get_all_currencies`/`_get_active_langs` 走 CachedModel ormcache（stable）接线。
- `ir.default` 的 `_get`/`set`/`discard_values`、`ir.module.module` 的 `_update_translations`/
  `_load_non_installed_modules_manifest_terms` 均为动态调用（对应 unit base-ir-model-data /
  base-ir-module）。
