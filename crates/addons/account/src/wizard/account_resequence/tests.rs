//! Tests of the wizards ported by unit account-wiz-account_resequence.
//!
//! The Python files carry no doctests and their transactional suites need
//! PostgreSQL, so the expectations below come from the Python source itself.
//! The tests run on no-database fixtures (`Registry::init` +
//! `Environment::new(Cursor::null(..), SUPERUSER_ID, ..)` + cached values),
//! with stand-ins for the helpers the wizards inherit or call across units
//! (`account.move._get_sequence_format_param`, `_get_chain_info`,
//! `onboarding.onboarding.step`, the base `create`/`default_get` of the
//! chains), following the fixture patterns of the odoo-orm and
//! account_move_send_wizard tests.

use std::sync::Arc;

use chrono::NaiveDate;
use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;
use odoo_orm::utils::SUPERUSER_ID;

use super::accrued_orders::{ellipsis, AccountAccruedOrdersWizard};
use super::partner_merge::BasePartnerMergeAutomaticWizard;
use super::py_format_str;
use super::resequence::AccountResequenceWizard;
use super::secure_entries::AccountSecureEntriesWizard;
use super::setup_wizards::{AccountFinancialYearOp, AccountSetupBankManualConfig};
use super::validate_move::ValidateAccountMove;

// ---------------------------------------------------------------------------
// The fixture helpers (the patterns of the odoo-orm tests).
// ---------------------------------------------------------------------------

/// Consume every argument (the stand-ins accept whatever the wizard passes).
fn accept_all(args: &[Value], kwargs: &Object) -> OdooResult<()> {
    let mut p = Params::new(args, kwargs);
    let (_rest_args, _rest_kwargs) = p.remaining();
    p.done()
}

/// Add a field to a class, the way the registry setup would resolve it.
fn add_field(class: &mut ModelClass, field: FieldDef) {
    let name = field.name.clone();
    let mut field = field;
    field.setup_attrs(class.name.as_str(), &name);
    class.fields.insert(name, field);
}

/// Register one method on a class.
fn add_method(class: &mut ModelClass, method: Method) {
    let chain = Arc::new(MethodChain::from_methods(vec![method]));
    class
        .methods
        .insert(chain.get(0).expect("non-empty chain").name.to_string(), chain);
}

/// The log-access fields every model carries (`_log_access = True`).
fn log_access_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::many2one("create_uid", "res.users"),
        FieldDef::datetime("create_date"),
        FieldDef::many2one("write_uid", "res.users"),
        FieldDef::datetime("write_date"),
    ]
}

/// A minimal model class: the `id` field plus the given ones and methods.
fn simple_class(name: &str, fields: Vec<FieldDef>, methods: Vec<Method>) -> ModelClass {
    let mut class = ModelClass::new(name, ModelMeta::new(name));
    add_field(&mut class, FieldDef::id());
    for field in log_access_fields() {
        add_field(&mut class, field);
    }
    for field in fields {
        add_field(&mut class, field);
    }
    // the base methods of the ORM (the registry prepends them to every
    // model's chain; `check_access` passes in superuser mode)
    for method in odoo_orm::models::base_model_methods() {
        add_method(&mut class, method);
    }
    for method in methods {
        add_method(&mut class, method);
    }
    class
}

/// A wizard model class: its fields and methods plus the base methods.
fn wizard_class(name: &str, meta: ModelMeta, fields: Vec<FieldDef>, methods: Vec<Method>) -> ModelClass {
    let mut class = ModelClass::new(name, meta);
    add_field(&mut class, FieldDef::id());
    for field in log_access_fields() {
        add_field(&mut class, field);
    }
    for field in fields {
        add_field(&mut class, field);
    }
    for method in odoo_orm::models::base_model_methods() {
        add_method(&mut class, method);
    }
    for method in methods {
        add_method(&mut class, method);
    }
    class
}

/// Build the fixture environment over ``registry`` (a null cursor: every
/// statement succeeds and queries return no rows).
#[allow(dead_code)]
fn fixture_env(name: &str, context: Object, registry: Registry) -> (Environment, Arc<Registry>) {
    let env = Environment::new(Cursor::null(name), SUPERUSER_ID, context, true, Arc::new(registry))
        .expect("fixture environment");
    let registry = env.registry().clone();
    (env, registry)
}

/// Cache ``value`` for ``field`` on ``recs``, the way a fetch of stored values
/// would.
async fn cache_value(env: &Environment, recs: &Records, field_name: &str, value: Value) {
    let field = env
        .registry()
        .get_model(recs.model_name())
        .expect("model class")
        .get_field(field_name)
        .expect("field")
        .clone();
    env.cache().set(recs, &field, value, false).await.expect("cache set");
}

/// Cache the given values on a new record of ``class``.
async fn record(env: &Environment, class: &Arc<ModelClass>, id: i64, values: Object) -> Records {
    let recs = Records::new(env.clone(), Arc::clone(class), vec![Id::Db(id)]);
    for (name, value) in &values {
        cache_value(env, &recs, name, value.clone()).await;
    }
    recs
}

/// Call a method of the fixture by name, like the RPC layer would.
async fn call(recs: &Records, method_name: &str, args: &[Value]) -> OdooResult<Ret> {
    recs.call(method_name, args, &Object::new()).await
}

/// The value of a call result known to carry one.
fn value_of(ret: Ret, what: &str) -> Value {
    match ret {
        Ret::Value(value) => value,
        _ => panic!("{what} did not return a value: {ret:?}"),
    }
}

/// The error text of a failing call.
async fn err_of(recs: &Records, method_name: &str, args: &[Value]) -> String {
    match call(recs, method_name, args).await {
        Ok(ret) => panic!("{method_name} unexpectedly returned {ret:?}"),
        Err(err) => err.to_string(),
    }
}

/// A date helper for the fixtures.
fn date(y: i32, m: u32, d: u32) -> Value {
    Value::from(NaiveDate::from_ymd_opt(y, m, d).expect("valid fixture date"))
}

/// The `res.users`/`res.partner` pair every fixture needs (the environment
/// reads the user language and timezone through them).
fn add_users_models(registry: &mut Registry) {
    registry.set_model(
        "res.users",
        Arc::new(simple_class(
            "res.users",
            vec![
                FieldDef::char("lang"),
                FieldDef::char("tz"),
                FieldDef::many2one("company_id", "res.company"),
                FieldDef::many2one("partner_id", "res.partner"),
            ],
            Vec::new(),
        )),
    );
    registry.set_model("res.partner", Arc::new(simple_class("res.partner", vec![FieldDef::char("lang")], Vec::new())));
}

// ---------------------------------------------------------------------------
// `ellipsis` (accrued_orders.py:10).
// ---------------------------------------------------------------------------

#[test]
fn test_ellipsis_cuts_long_strings() {
    // `ellipsis("123456789012345678901234", 20)` — 17 characters + '...'
    assert_eq!(ellipsis("123456789012345678901234", 20), "12345678901234567...");
}

#[test]
fn test_ellipsis_keeps_short_strings() {
    assert_eq!(ellipsis("short", 20), "short");
    assert_eq!(ellipsis("", 3), "");
    // exactly the limit is kept as-is
    assert_eq!(ellipsis("abcdefghijklmnopqrst", 20), "abcdefghijklmnopqrst");
}

// ---------------------------------------------------------------------------
// `py_format_str` — the `str.format` of the sequence templates
// (`_get_sequence_format_param` shapes).
// ---------------------------------------------------------------------------

#[test]
fn test_py_format_str_monthly_sequence() {
    // `{prefix1}{year:0{year_length}d}{month:02d}{seq:0{seq_length}d}{suffix}`
    let values = vals!({
        "prefix1": "INV/",
        "year": 2024,
        "month": 5,
        "seq": 7,
        "suffix": "",
        "year_length": 4,
        "year_end_length": 0,
        "seq_length": 5,
    });
    let format = "{prefix1}{year:0{year_length}d}{month:02d}{seq:0{seq_length}d}{suffix}";
    assert_eq!(py_format_str(format, &values).unwrap(), "INV/20240500007");
}

#[test]
fn test_py_format_str_year_range_sequence() {
    // `{prefix1}{year:0{year_length}d}{year_end:0{year_end_length}d}{seq:0{seq_length}d}{suffix}`
    let values = vals!({
        "prefix1": "INV/",
        "year": 24,
        "year_end": 25,
        "seq": 1,
        "suffix": "",
        "year_length": 2,
        "year_end_length": 2,
        "seq_length": 5,
    });
    let format = "{prefix1}{year:0{year_length}d}{year_end:0{year_end_length}d}{seq:0{seq_length}d}{suffix}";
    assert_eq!(py_format_str(format, &values).unwrap(), "INV/242500001");
}

#[test]
fn test_py_format_str_missing_key_and_bad_spec() {
    // a KeyError of `str.format`
    let values = vals!({"seq": 1});
    assert!(py_format_str("{nope}", &values).is_err());
    // a spec the sequence formats never produce
    assert!(py_format_str("{seq:>5}", &values).is_err());
}

// ---------------------------------------------------------------------------
// `AccountResequenceWizard`.
// ---------------------------------------------------------------------------

// The `account.move` stand-ins the wizard reads.
method! {
    /// `account.move._deduce_sequence_number_reset(name)` (sequence_mixin.py:194):
    /// the monthly reset, the shape of an invoice sequence.
    pub async fn deduce_sequence_number_reset(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!("month")))
    }
}

method! {
    /// `account.move._get_sequence_format_param(previous)` (sequence_mixin.py:314):
    /// the format and values of a monthly `INV/20240500001`-like sequence.
    pub async fn get_sequence_format_param(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!([
            "{prefix1}{year:0{year_length}d}{month:02d}{seq:0{seq_length}d}{suffix}",
            v!({
                "prefix1": "INV/",
                "year": 2024,
                "month": 5,
                "seq": 1,
                "suffix": "",
                "year_length": 4,
                "year_end_length": 0,
                "seq_length": 5,
            }),
        ])))
    }
}

method! {
    /// `account.move._get_sequence_date_range(reset)` (sequence_mixin.py:120):
    /// the month of May 2024.
    pub async fn get_sequence_date_range(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(Value::Tuple(vec![
            date(2024, 5, 1),
            date(2024, 5, 31),
            Value::Null,
            Value::Null,
        ])))
    }
}

method! {
    /// The stand-in of `BaseModel.default_get`: no defaults in the fixture.
    pub async fn base_default_get(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `res.lang._get_data(code=...)`: the asked language data.
    pub async fn lang_get_data(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let code: String = p.opt("code")?.ok_or_else(|| OdooError::internal("_get_data() missing 'code'"))?;
        p.done()?;
        Ok(Ret::Value(v!({
            "id": 1,
            "code": code,
            "date_format": "%Y-%m-%d",
            "time_format": "%H:%M:%S",
            "decimal_point": ".",
            "thousands_sep": ",",
            "grouping": ",",
        })))
    }
}

method! {
    /// `res.lang.get_installed()`: the installed `(code, name)` pairs, en_US here.
    pub async fn lang_get_installed(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!([v!(["en_US", "English"])])))
    }
}

/// The `account.resequence.wizard` fixture.
fn resequence_fixture(name: &str, context: Object) -> (Environment, Arc<ModelClass>) {
    let mut class = wizard_class(
        "account.resequence.wizard",
        ModelMeta::new("account.resequence.wizard").transient(),
        AccountResequenceWizard.fields(),
        AccountResequenceWizard.methods(),
    );
    // the default_get chain: the unit implementation first, then the base stand-in
    let chain = vec![Method::new("default_get", super::resequence::default_get), Method::new("default_get", base_default_get)];
    class.methods.insert("default_get".to_string(), Arc::new(MethodChain::from_methods(chain)));

    let mut registry = Registry::init(name, Vec::new());
    registry.set_model("account.resequence.wizard", Arc::new(class));
    registry.set_model(
        "account.move",
        Arc::new(simple_class(
            "account.move",
            vec![
                FieldDef::many2one("journal_id", "account.journal"),
                FieldDef::many2one("company_id", "res.company"),
                FieldDef::many2one("origin_payment_id", "account.payment"),
                FieldDef::selection("move_type", SelectionSpec::Static(vec![])),
                FieldDef::char("name"),
                FieldDef::date("date"),
                FieldDef::char("state"),
                FieldDef::char("sequence_prefix"),
                FieldDef::integer("sequence_number"),
            ],
            vec![
                Method::new("_deduce_sequence_number_reset", deduce_sequence_number_reset),
                Method::new("_get_sequence_format_param", get_sequence_format_param),
                Method::new("_get_sequence_date_range", get_sequence_date_range),
            ],
        )),
    );
    registry.set_model(
        "account.journal",
        Arc::new(simple_class(
            "account.journal",
            vec![FieldDef::boolean("refund_sequence"), FieldDef::boolean("payment_sequence")],
            Vec::new(),
        )),
    );
    registry.set_model(
        "res.company",
        Arc::new(simple_class(
            "res.company",
            vec![
                FieldDef::integer("fiscalyear_last_day"),
                FieldDef::selection("fiscalyear_last_month", SelectionSpec::Static(vec![])),
                FieldDef::many2one("partner_id", "res.partner"),
            ],
            Vec::new(),
        )),
    );
    registry.set_model(
        "res.lang",
        Arc::new(simple_class(
            "res.lang",
            Vec::new(),
            vec![Method::new("_get_data", lang_get_data), Method::new("get_installed", lang_get_installed)],
        )),
    );

    add_users_models(&mut registry);
    let env = Environment::new(Cursor::null(name), SUPERUSER_ID, context, true, Arc::new(registry))
        .expect("fixture environment");
    let class = env.registry().get_model("account.resequence.wizard").expect("wizard class");
    (env, class)
}

/// Cache a company and two journals on the fixture.
async fn cache_companies_and_journals(env: &Environment) {
    let company = env.model("res.company").browse(vec![Id::Db(1)]);
    cache_value(env, &company, "fiscalyear_last_day", Value::Int(31)).await;
    cache_value(env, &company, "fiscalyear_last_month", v!("12")).await;
    let journal = env.model("account.journal").browse(vec![Id::Db(10)]);
    cache_value(env, &journal, "refund_sequence", Value::Bool(false)).await;
    cache_value(env, &journal, "payment_sequence", Value::Bool(false)).await;
    let journal = env.model("account.journal").browse(vec![Id::Db(11)]);
    cache_value(env, &journal, "refund_sequence", Value::Bool(false)).await;
    cache_value(env, &journal, "payment_sequence", Value::Bool(false)).await;
}

#[tokio::test]
async fn test_default_get_fills_the_active_moves() {
    let (env, _class) = resequence_fixture(
        "test_reseq_default_get",
        vals! {"active_model": "account.move", "active_ids": v!([1, 2])},
    );
    cache_companies_and_journals(&env).await;
    // two moves of the journal 10
    let mv = env.model("account.move").browse(vec![Id::Db(1)]);
    cache_value(&env, &mv, "journal_id", Value::Int(10)).await;
    cache_value(&env, &mv, "move_type", v!("out_invoice")).await;
    cache_value(&env, &mv, "origin_payment_id", Value::Bool(false)).await;
    let mv = env.model("account.move").browse(vec![Id::Db(2)]);
    cache_value(&env, &mv, "journal_id", Value::Int(10)).await;
    cache_value(&env, &mv, "move_type", v!("out_invoice")).await;
    cache_value(&env, &mv, "origin_payment_id", Value::Bool(false)).await;

    let wizard = env.model("account.resequence.wizard").browse(());
    let values = value_of(call(&wizard, "default_get", &[v!(["move_ids"])]).await.unwrap(), "default_get");
    let move_ids = values.get("move_ids").and_then(Value::as_slice).expect("move_ids command list");
    assert_eq!(move_ids.len(), 1);
    let command = move_ids[0].as_slice().expect("command triple");
    assert_eq!(command[0], v!(6));
    assert_eq!(command[2], v!([1, 2]));
}

#[tokio::test]
async fn test_default_get_rejects_moves_of_different_journals() {
    let (env, _class) = resequence_fixture(
        "test_reseq_default_get_journals",
        vals! {"active_model": "account.move", "active_ids": v!([1, 2])},
    );
    cache_companies_and_journals(&env).await;
    let mv = env.model("account.move").browse(vec![Id::Db(1)]);
    cache_value(&env, &mv, "journal_id", Value::Int(10)).await;
    cache_value(&env, &mv, "move_type", v!("out_invoice")).await;
    cache_value(&env, &mv, "origin_payment_id", Value::Bool(false)).await;
    let mv = env.model("account.move").browse(vec![Id::Db(2)]);
    cache_value(&env, &mv, "journal_id", Value::Int(11)).await;
    cache_value(&env, &mv, "move_type", v!("out_invoice")).await;
    cache_value(&env, &mv, "origin_payment_id", Value::Bool(false)).await;

    let wizard = env.model("account.resequence.wizard").browse(());
    let err = err_of(&wizard, "default_get", &[v!(["move_ids"])]).await;
    assert!(err.contains("You can only resequence items from the same journal"), "{err}");
}

#[tokio::test]
async fn test_default_get_rejects_mixed_refund_types() {
    let (env, _class) = resequence_fixture(
        "test_reseq_default_get_refunds",
        vals! {"active_model": "account.move", "active_ids": v!([1, 2])},
    );
    cache_companies_and_journals(&env).await;
    let journal = env.model("account.journal").browse(vec![Id::Db(10)]);
    cache_value(&env, &journal, "refund_sequence", Value::Bool(true)).await;
    let mv = env.model("account.move").browse(vec![Id::Db(1)]);
    cache_value(&env, &mv, "journal_id", Value::Int(10)).await;
    cache_value(&env, &mv, "move_type", v!("out_invoice")).await;
    cache_value(&env, &mv, "origin_payment_id", Value::Bool(false)).await;
    let mv = env.model("account.move").browse(vec![Id::Db(2)]);
    cache_value(&env, &mv, "journal_id", Value::Int(10)).await;
    cache_value(&env, &mv, "move_type", v!("out_refund")).await;
    cache_value(&env, &mv, "origin_payment_id", Value::Bool(false)).await;

    let wizard = env.model("account.resequence.wizard").browse(());
    let err = err_of(&wizard, "default_get", &[v!(["move_ids"])]).await;
    assert!(
        err.contains("The sequences of this journal are different for Invoices and Refunds"),
        "{err}"
    );
}

#[tokio::test]
async fn test_default_get_rejects_mixed_payment_moves() {
    let (env, _class) = resequence_fixture(
        "test_reseq_default_get_payments",
        vals! {"active_model": "account.move", "active_ids": v!([1, 2])},
    );
    cache_companies_and_journals(&env).await;
    let journal = env.model("account.journal").browse(vec![Id::Db(10)]);
    cache_value(&env, &journal, "payment_sequence", Value::Bool(true)).await;
    let mv = env.model("account.move").browse(vec![Id::Db(1)]);
    cache_value(&env, &mv, "journal_id", Value::Int(10)).await;
    cache_value(&env, &mv, "move_type", v!("out_invoice")).await;
    cache_value(&env, &mv, "origin_payment_id", Value::Bool(false)).await;
    let mv = env.model("account.move").browse(vec![Id::Db(2)]);
    cache_value(&env, &mv, "journal_id", Value::Int(10)).await;
    cache_value(&env, &mv, "move_type", v!("out_invoice")).await;
    cache_value(&env, &mv, "origin_payment_id", Value::Int(99)).await;

    let wizard = env.model("account.resequence.wizard").browse(());
    let err = err_of(&wizard, "default_get", &[v!(["move_ids"])]).await;
    assert!(
        err.contains("The sequences of this journal are different for Payments and non-Payments"),
        "{err}"
    );
}

#[tokio::test]
async fn test_default_get_without_move_ids_keeps_the_defaults() {
    let (env, _class) = resequence_fixture(
        "test_reseq_default_get_other",
        vals! {"active_model": "account.move", "active_ids": v!([1])},
    );
    let wizard = env.model("account.resequence.wizard").browse(());
    // `if 'move_ids' not in fields: return values`
    let values = value_of(call(&wizard, "default_get", &[v!(["ordering"])]).await.unwrap(), "default_get");
    assert!(!values.contains_key("move_ids"));
}

#[tokio::test]
async fn test_compute_preview_moves_collapses_into_ellipsis() {
    let (env, class) = resequence_fixture("test_reseq_preview", Object::new());
    let wizard = record(
        &env,
        &class,
        1,
        vals! {
            "new_values": r#"{"1": {"id": 1, "new_by_name": "A", "new_by_date": "A", "server-date": "2024-05-01"},
                               "2": {"id": 2, "new_by_name": "A", "new_by_date": "A", "server-date": "2024-05-02"},
                               "3": {"id": 3, "new_by_name": "A", "new_by_date": "A", "server-date": "2024-05-03"},
                               "4": {"id": 4, "new_by_name": "A", "new_by_date": "A", "server-date": "2024-05-04"},
                               "5": {"id": 5, "new_by_name": "B", "new_by_date": "B", "server-date": "2024-05-05"}}"#,
            "ordering": "keep",
            "sequence_number_reset": "never",
        },
    )
    .await;
    call(&wizard, "_compute_preview_moves", &[]).await.unwrap();
    let preview = wizard.get("preview_moves").await.expect("preview");
    let preview = Value::from_json(serde_json::from_str::<serde_json::Value>(&preview.to_string()).expect("json"));
    assert_eq!(preview.get("ordering"), Some(&v!("keep")));
    let change_lines = preview.get("changeLines").and_then(Value::as_slice).expect("changeLines");
    assert_eq!(change_lines.len(), 5, "{preview:?}");
    // the lines are sorted by descending server-date: the first three shown,
    // the fourth collapsed, the last one (of the sort) shown after the run
    assert_eq!(change_lines[0].get("id"), Some(&v!(5)));
    assert_eq!(change_lines[1].get("id"), Some(&v!(4)));
    assert_eq!(change_lines[2].get("id"), Some(&v!(3)));
    let ellipsis_line = change_lines[3].as_object().expect("ellipsis line");
    assert_eq!(ellipsis_line.get("id"), Some(&v!("other_1")));
    assert_eq!(ellipsis_line.get("current_name"), Some(&v!("... (1 other)")));
    assert_eq!(ellipsis_line.get("new_by_name"), Some(&v!("...")));
    assert_eq!(change_lines[4].get("id"), Some(&v!(1)));
}

#[tokio::test]
async fn test_compute_new_values_renumbers_by_name_and_date() {
    let (env, class) = resequence_fixture("test_reseq_new_values", Object::new());
    let wizard = record(
        &env,
        &class,
        1,
        vals! {
            "first_name": "INV/20240500001",
            "sequence_number_reset": "month",
        },
    )
    .await;
    // the moves of the wizard (move_ids), with their cached fields
    cache_value(&env, &wizard, "move_ids", Value::from_vec(vec![Value::Int(1), Value::Int(2), Value::Int(3)])).await;
    let company = env.model("res.company").browse(vec![Id::Db(1)]);
    cache_value(&env, &company, "fiscalyear_last_day", Value::Int(31)).await;
    cache_value(&env, &company, "fiscalyear_last_month", v!("12")).await;
    // the language resolution chain `env.user.company_id.partner_id.lang`
    let user = env.model("res.users").browse(vec![Id::Db(SUPERUSER_ID)]);
    cache_value(&env, &user, "company_id", Value::Int(1)).await;
    cache_value(&env, &company, "partner_id", Value::Int(2)).await;
    let partner = env.model("res.partner").browse(vec![Id::Db(2)]);
    cache_value(&env, &partner, "lang", v!("en_US")).await;
    for (i, id) in [1, 2, 3].into_iter().enumerate() {
        let mv = env.model("account.move").browse(vec![Id::Db(id)]);
        cache_value(&env, &mv, "company_id", Value::Int(1)).await;
        cache_value(&env, &mv, "date", date(2024, 5, 1 + i as u32)).await;
        cache_value(&env, &mv, "name", Value::from(format!("INV/202405000{id}"))).await;
        cache_value(&env, &mv, "state", v!("posted")).await;
        cache_value(&env, &mv, "sequence_prefix", v!("INV/202405")).await;
        cache_value(&env, &mv, "sequence_number", Value::Int(id)).await;
    }

    call(&wizard, "_compute_new_values", &[]).await.unwrap();
    let new_values = wizard.get("new_values").await.expect("new_values");
    let new_values = Value::from_json(serde_json::from_str::<serde_json::Value>(&new_values.to_string()).expect("json"));
    let first = new_values.get("1").and_then(Value::as_object).expect("move 1");
    assert_eq!(first.get("id"), Some(&v!(1)));
    assert_eq!(first.get("current_name"), Some(&v!("INV/2024050001")));
    assert_eq!(first.get("server-date"), Some(&v!("2024-05-01")));
    assert_eq!(first.get("server-year-start-date"), Some(&v!("2024-05-01")));
    assert_eq!(first.get("new_by_name"), Some(&v!("INV/20240500001")), "{first:?}");
    assert_eq!(first.get("new_by_date"), Some(&v!("INV/20240500001")));
    let third = new_values.get("3").and_then(Value::as_object).expect("move 3");
    assert_eq!(third.get("new_by_name"), Some(&v!("INV/20240500003")), "{third:?}");
}

// ---------------------------------------------------------------------------
// `ValidateAccountMove`.
// ---------------------------------------------------------------------------

/// The `validate.account.move` fixture.
fn validate_fixture(name: &str, context: Object) -> (Environment, Arc<ModelClass>) {
    let mut class = wizard_class(
        "validate.account.move",
        ModelMeta::new("validate.account.move").transient(),
        ValidateAccountMove.fields(),
        ValidateAccountMove.methods(),
    );
    // the default_get chain: the unit implementation first, then the base stand-in
    let chain = vec![Method::new("default_get", super::validate_move::default_get), Method::new("default_get", base_default_get)];
    class.methods.insert("default_get".to_string(), Arc::new(MethodChain::from_methods(chain)));
    let mut registry = Registry::init(name, Vec::new());
    registry.set_model("validate.account.move", Arc::new(class));
    registry.set_model(
        "account.move",
        Arc::new(simple_class(
            "account.move",
            vec![
                FieldDef::many2one("journal_id", "account.journal"),
                FieldDef::selection("move_type", SelectionSpec::Static(vec![])),
                FieldDef::date("date"),
                FieldDef::date("invoice_date"),
                FieldDef::boolean("restrict_mode_hash_table"),
                FieldDef::boolean("abnormal_date_warning"),
                FieldDef::boolean("abnormal_amount_warning"),
                FieldDef::many2one("partner_id", "res.partner"),
                FieldDef::one2many("line_ids", "account.move.line", "move_id"),
            ],
            Vec::new(),
        )),
    );
    registry.set_model("account.journal", Arc::new(simple_class("account.journal", Vec::new(), Vec::new())));
    registry.set_model("account.move.line", Arc::new(simple_class("account.move.line", Vec::new(), Vec::new())));
    registry.set_model("res.partner", Arc::new(simple_class("res.partner", Vec::new(), Vec::new())));

    add_users_models(&mut registry);
    let env = Environment::new(Cursor::null(name), SUPERUSER_ID, context, true, Arc::new(registry))
        .expect("fixture environment");
    let class = env.registry().get_model("validate.account.move").expect("wizard class");
    (env, class)
}

#[tokio::test]
async fn test_compute_is_entries() {
    let (env, class) = validate_fixture("test_validate_is_entries", Object::new());
    let wizard = record(&env, &class, 1, vals! {"move_ids": v!([1, 2])}).await;
    let mv = env.model("account.move").browse(vec![Id::Db(1)]);
    cache_value(&env, &mv, "move_type", v!("entry")).await;
    let mv = env.model("account.move").browse(vec![Id::Db(2)]);
    cache_value(&env, &mv, "move_type", v!("out_invoice")).await;

    call(&wizard, "_compute_is_entries", &[]).await.unwrap();
    assert_eq!(wizard.get("is_entries").await.unwrap(), v!(true));
}

#[tokio::test]
async fn test_compute_is_entries_without_entries() {
    let (env, class) = validate_fixture("test_validate_is_entries2", Object::new());
    let wizard = record(&env, &class, 1, vals! {"move_ids": v!([1])}).await;
    let mv = env.model("account.move").browse(vec![Id::Db(1)]);
    cache_value(&env, &mv, "move_type", v!("out_invoice")).await;

    call(&wizard, "_compute_is_entries", &[]).await.unwrap();
    assert_eq!(wizard.get("is_entries").await.unwrap(), v!(false));
}

#[tokio::test]
async fn test_compute_display_force_hash() {
    let (env, class) = validate_fixture("test_validate_force_hash", Object::new());
    let wizard = record(&env, &class, 1, vals! {"move_ids": v!([1, 2])}).await;
    let mv = env.model("account.move").browse(vec![Id::Db(1)]);
    cache_value(&env, &mv, "restrict_mode_hash_table", Value::Bool(true)).await;
    let mv = env.model("account.move").browse(vec![Id::Db(2)]);
    cache_value(&env, &mv, "restrict_mode_hash_table", Value::Bool(false)).await;

    call(&wizard, "_compute_display_force_hash", &[]).await.unwrap();
    assert_eq!(wizard.get("display_force_hash").await.unwrap(), v!(true));
}

#[tokio::test]
async fn test_default_get_needs_active_model() {
    let (env, _class) = validate_fixture("test_validate_default_get", Object::new());
    let wizard = env.model("validate.account.move").browse(());
    // `raise UserError(_("Missing 'active_model' in context."))`
    let err = err_of(&wizard, "default_get", &[v!(["move_ids"])]).await;
    assert!(err.contains("Missing 'active_model' in context."), "{err}");
}

// ---------------------------------------------------------------------------
// `AccountAccruedOrdersWizard`.
// ---------------------------------------------------------------------------

/// The `account.accrued.orders.wizard` fixture.
fn accrued_fixture(name: &str, context: Object) -> (Environment, Arc<ModelClass>) {
    let class = wizard_class(
        "account.accrued.orders.wizard",
        ModelMeta::new("account.accrued.orders.wizard").check_company_auto(true).transient(),
        AccountAccruedOrdersWizard.fields(),
        AccountAccruedOrdersWizard.methods(),
    );
    let mut registry = Registry::init(name, Vec::new());
    registry.set_model("account.accrued.orders.wizard", Arc::new(class));
    registry.set_model("account.move", Arc::new(simple_class("account.move", Vec::new(), Vec::new())));
    registry.set_model(
        "res.company",
        Arc::new(simple_class("res.company", vec![FieldDef::many2one("currency_id", "res.currency")], Vec::new())),
    );
    registry.set_model(
        "res.currency",
        Arc::new(simple_class("res.currency", Vec::new(), Vec::new())),
    );
    registry.set_model(
        "res.lang",
        Arc::new(simple_class("res.lang", Vec::new(), vec![Method::new("_get_data", lang_get_data)])),
    );

    add_users_models(&mut registry);
    let env = Environment::new(Cursor::null(name), SUPERUSER_ID, context, true, Arc::new(registry))
        .expect("fixture environment");
    let class = env.registry().get_model("account.accrued.orders.wizard").expect("wizard class");
    (env, class)
}

#[tokio::test]
async fn test_merge_aml_vals_merges_and_weights() {
    // Two lines on the same account blend into one; the `amount_currency` of
    // the merged line is zeroed out and the analytic distributions are
    // weighted by each line's own balance (accrued_orders.py:145-183).
    let vals_list = v!([
        v!({
            "name": "line1",
            "debit": 100.0,
            "credit": 0.0,
            "account_id": 5,
            "amount_currency": 100.0,
            "analytic_distribution": v!({"7": 1.0}),
        }),
        v!({
            "name": "line2",
            "debit": 0.0,
            "credit": 50.0,
            "account_id": 5,
            "analytic_distribution": v!({"7": 0.5, "8": 0.5}),
        }),
        v!({
            "name": "other",
            "debit": 10.0,
            "credit": 0.0,
            "account_id": 6,
        }),
    ]);
    let (env, _class) = accrued_fixture("test_accrued_merge", Object::new());
    let wizard = env.model("account.accrued.orders.wizard").browse(());
    let merged = value_of(call(&wizard, "_merge_aml_vals", &[vals_list]).await.unwrap(), "_merge_aml_vals");
    let merged = merged.as_slice().expect("merged list");
    assert_eq!(merged.len(), 2, "{merged:?}");

    let first = merged[0].as_object().expect("merged vals");
    assert_eq!(first.get("account_id"), Some(&v!(5)));
    // balances [100 - 0, 0 - 50] — total 50 → debit 50
    assert_eq!(first.get("debit"), Some(&v!(50.0)));
    assert_eq!(first.get("credit"), Some(&v!(0.0)));
    // a merged line's `amount_currency` is zeroed out
    assert_eq!(first.get("amount_currency"), Some(&v!(0.0)));
    // weights: |100|/150 and |−50|/150 — distribution 7 gets
    // 1.0*(100/150) + 0.5*(50/150), distribution 8 gets 0.5*(50/150)
    let distribution = first.get("analytic_distribution").and_then(Value::as_object).expect("distribution");
    let seven = distribution.get("7").and_then(Value::to_f64).expect("7");
    let eight = distribution.get("8").and_then(Value::to_f64).expect("8");
    assert!((seven - (2.0 / 3.0 + 1.0 / 6.0)).abs() < 1e-9, "{distribution:?}");
    assert!((eight - (1.0 / 6.0)).abs() < 1e-9, "{distribution:?}");

    let second = merged[1].as_object().expect("single line");
    assert_eq!(second.get("account_id"), Some(&v!(6)));
    assert_eq!(second.get("debit"), Some(&v!(10.0)));
}

#[tokio::test]
async fn test_compute_reversal_date_advances_one_day() {
    let (env, class) = accrued_fixture("test_accrued_reversal", Object::new());
    let wizard = record(&env, &class, 1, vals! {"date": date(2024, 5, 31), "reversal_date": Value::Bool(false)}).await;
    call(&wizard, "_compute_reversal_date", &[]).await.unwrap();
    assert_eq!(wizard.get("reversal_date").await.unwrap(), date(2024, 6, 1));
}

#[tokio::test]
async fn test_compute_reversal_date_keeps_a_later_date() {
    let (env, class) = accrued_fixture("test_accrued_reversal2", Object::new());
    let wizard = record(&env, &class, 1, vals! {"date": date(2024, 5, 31), "reversal_date": date(2024, 6, 15)}).await;
    call(&wizard, "_compute_reversal_date", &[]).await.unwrap();
    assert_eq!(wizard.get("reversal_date").await.unwrap(), date(2024, 6, 15));
}

// ---------------------------------------------------------------------------
// `AccountFinancialYearOp`.
// ---------------------------------------------------------------------------

/// The `account.financial.year.op` fixture.
fn fiscalyear_fixture(name: &str) -> (Environment, Arc<ModelClass>) {
    let class = wizard_class(
        "account.financial.year.op",
        ModelMeta::new("account.financial.year.op").transient(),
        AccountFinancialYearOp.fields(),
        AccountFinancialYearOp.methods(),
    );
    let mut registry = Registry::init(name, Vec::new());
    registry.set_model("account.financial.year.op", Arc::new(class));
    registry.set_model("res.company", Arc::new(simple_class("res.company", Vec::new(), Vec::new())));

    add_users_models(&mut registry);
    let env = Environment::new(Cursor::null(name), SUPERUSER_ID, Object::new(), true, Arc::new(registry))
        .expect("fixture environment");
    let class = env.registry().get_model("account.financial.year.op").expect("wizard class");
    (env, class)
}

#[tokio::test]
async fn test_check_fiscalyear_accepts_feb_29_2020() {
    let (env, class) = fiscalyear_fixture("test_fiscalyear_ok");
    // We try if the date exists in 2020, which is a leap year.
    let wiz = record(&env, &class, 1, vals! {"fiscalyear_last_day": 29, "fiscalyear_last_month": "2"}).await;
    call(&wiz, "_check_fiscalyear", &[]).await.expect("February 29 exists in 2020");
}

#[tokio::test]
async fn test_check_fiscalyear_rejects_day_out_of_range() {
    let (env, class) = fiscalyear_fixture("test_fiscalyear_ko");
    let wiz = record(&env, &class, 1, vals! {"fiscalyear_last_day": 30, "fiscalyear_last_month": "2"}).await;
    let err = err_of(&wiz, "_check_fiscalyear", &[]).await;
    assert!(
        err.contains("Incorrect fiscal year date: day is out of range for month. Month: 2; Day: 30"),
        "{err}"
    );
}

// ---------------------------------------------------------------------------
// `AccountSecureEntriesWizard`.
// ---------------------------------------------------------------------------

/// The `account.secure.entries.wizard` fixture.
fn secure_fixture(name: &str) -> (Environment, Arc<ModelClass>) {
    let class = wizard_class(
        "account.secure.entries.wizard",
        ModelMeta::new("account.secure.entries.wizard").transient(),
        AccountSecureEntriesWizard.fields(),
        AccountSecureEntriesWizard.methods(),
    );
    let mut registry = Registry::init(name, Vec::new());
    registry.set_model("account.secure.entries.wizard", Arc::new(class));
    registry.set_model("account.move", Arc::new(simple_class("account.move", Vec::new(), Vec::new())));
    registry.set_model("res.company", Arc::new(simple_class("res.company", Vec::new(), Vec::new())));
    registry.set_model("account.journal", Arc::new(simple_class("account.journal", Vec::new(), Vec::new())));
    registry.set_model(
        "account.bank.statement.line",
        Arc::new(simple_class("account.bank.statement.line", Vec::new(), Vec::new())),
    );

    add_users_models(&mut registry);
    let env = Environment::new(Cursor::null(name), SUPERUSER_ID, Object::new(), true, Arc::new(registry))
        .expect("fixture environment");
    let class = env.registry().get_model("account.secure.entries.wizard").expect("wizard class");
    (env, class)
}

#[tokio::test]
async fn test_unhashed_domain_false_without_company() {
    let (env, _class) = secure_fixture("test_secure_domain_false");
    let wizard = env.model("account.secure.entries.wizard").browse(());
    // `if not (company_id and hash_date): return Domain.FALSE`
    let domain = value_of(
        call(&wizard, "_get_unhashed_moves_in_hashed_period_domain", &[Value::Bool(false), date(2024, 6, 30)]).await
            .unwrap(),
        "domain",
    );
    let expected = odoo_orm::domains::Domain::false_().iter_legacy();
    assert_eq!(domain.as_slice().unwrap_or(&[]), expected.as_slice(), "{domain:?}");
}

#[tokio::test]
async fn test_unhashed_domain_builds_the_conditions() {
    let (env, _class) = secure_fixture("test_secure_domain_conditions");
    let wizard = env.model("account.secure.entries.wizard").browse(());
    let domain = value_of(
        call(
            &wizard,
            "_get_unhashed_moves_in_hashed_period_domain",
            &[v!([5]), date(2024, 6, 30), v!([v!(["state", "=", "posted"])])],
        )
        .await
        .unwrap(),
        "domain",
    );
    // the same AND as the Python `Domain.AND([[...], domain])`
    let expected = odoo_orm::domains::Domain::and_all(vec![
        odoo_orm::domains::Domain::new(&v!([
            v!(["date", "<=", "2024-06-30"]),
            v!(["company_id", "child_of", 5]),
            v!(["inalterable_hash", "=", false]),
        ]))
        .unwrap(),
        odoo_orm::domains::Domain::new(&v!([v!(["state", "=", "posted"])])).unwrap(),
    ])
    .iter_legacy();
    assert_eq!(domain.as_slice().unwrap_or(&[]), expected.as_slice(), "{domain:?}");
}

#[tokio::test]
async fn test_compute_hash_date_falls_back_on_today() {
    let (env, class) = secure_fixture("test_secure_hash_today");
    let wizard = record(&env, &class, 1, vals! {"max_hash_date": Value::Bool(false), "hash_date": Value::Bool(false)}).await;
    call(&wizard, "_compute_hash_date", &[]).await.unwrap();
    // `wizard.max_hash_date or fields.Date.context_today(self)`
    let today = chrono::Local::now().date_naive();
    assert_eq!(wizard.get("hash_date").await.unwrap(), Value::from(today));
}

#[tokio::test]
async fn test_compute_hash_date_prefills_from_max_hash_date() {
    let (env, class) = secure_fixture("test_secure_hash_max");
    let wizard = record(&env, &class, 1, vals! {"max_hash_date": date(2024, 6, 30), "hash_date": Value::Bool(false)}).await;
    call(&wizard, "_compute_hash_date", &[]).await.unwrap();
    assert_eq!(wizard.get("hash_date").await.unwrap(), date(2024, 6, 30));
}

// ---------------------------------------------------------------------------
// `AccountSetupBankManualConfig`.
// ---------------------------------------------------------------------------

method! {
    /// The stand-in of the base `create`: returns the cleaned vals list for
    /// the assertions (the base implementation would create the records).
    pub async fn base_create(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(args.first().cloned().unwrap_or(Value::Bool(false))))
    }
}

/// The `account.setup.bank.manual.config` fixture.
fn bank_config_fixture(name: &str) -> (Environment, Arc<ModelClass>) {
    let mut class = wizard_class(
        "account.setup.bank.manual.config",
        ModelMeta::new("account.setup.bank.manual.config")
            .inherits(&[("res.partner.bank", "res_partner_bank_id")])
            .check_company_auto(true)
            .transient(),
        AccountSetupBankManualConfig.fields(),
        AccountSetupBankManualConfig.methods(),
    );
    // the create chain: the unit implementation first, then the stand-in
    let chain = vec![
        Method::new("create", super::setup_wizards::create_bank_manual_config),
        Method::new("create", base_create),
    ];
    class.methods.insert("create".to_string(), Arc::new(MethodChain::from_methods(chain)));

    let mut registry = Registry::init(name, Vec::new());
    registry.set_model("account.setup.bank.manual.config", Arc::new(class));
    registry.set_model("res.partner.bank", Arc::new(simple_class("res.partner.bank", Vec::new(), Vec::new())));
    registry.set_model(
        "account.journal",
        Arc::new(simple_class(
            "account.journal",
            vec![
                FieldDef::char("type"),
                FieldDef::many2one("bank_account_id", "res.partner.bank"),
                FieldDef::char("name"),
                FieldDef::char("code"),
                FieldDef::many2one("company_id", "res.company"),
            ],
            Vec::new(),
        )),
    );
    registry.set_model(
        "account.move",
        Arc::new(simple_class("account.move", vec![FieldDef::many2one("journal_id", "account.journal")], Vec::new())),
    );
    registry.set_model(
        "res.company",
        Arc::new(simple_class("res.company", vec![FieldDef::many2one("partner_id", "res.partner")], Vec::new())),
    );

    add_users_models(&mut registry);
    let env = Environment::new(
        Cursor::null(name),
        SUPERUSER_ID,
        vals! {"allowed_company_ids": v!([1])},
        true,
        Arc::new(registry),
    )
    .expect("fixture environment");
    let class = env.registry().get_model("account.setup.bank.manual.config").expect("wizard class");
    (env, class)
}

#[tokio::test]
async fn test_create_injects_partner_and_new_journal_name() {
    let (env, _class) = bank_config_fixture("test_bank_create");
    let wizard = env.model("account.setup.bank.manual.config").browse(());
    // This wizard is only used to setup an account for the current active
    // company, so we always inject the corresponding partner when creating
    // the model.
    let company = env.model("res.company").browse(vec![Id::Db(1)]);
    cache_value(&env, &company, "partner_id", Value::Int(2)).await;
    let vals_list = v!([v!({"account_number": "BE71096123456769", "extra": 1})]);
    let cleaned = value_of(call(&wizard, "create", &[vals_list]).await.unwrap(), "create");
    let vals = cleaned.as_slice().and_then(|items| items.first()).and_then(Value::as_object).expect("cleaned vals");
    assert_eq!(vals.get("partner_id"), Some(&v!(2)), "env.company.partner_id");
    assert_eq!(vals.get("new_journal_name"), Some(&v!("BE71096123456769")));
    assert_eq!(vals.get("extra"), Some(&v!(1)));
}

#[tokio::test]
#[ignore = "needs PostgreSQL: the domain optimizer asserts on ('id', '!=', False) before reaching the null cursor (ORM gap, see the status file)"]
async fn test_number_unlinked_journal_counts_on_the_null_cursor() {
    let (env, _class) = bank_config_fixture("test_bank_count");
    let wizard = env.model("account.setup.bank.manual.config").browse(());
    // the fixture cursor returns no rows: the count is 0
    let count = value_of(call(&wizard, "_number_unlinked_journal", &[v!("bank")]).await.unwrap(), "count");
    assert_eq!(count, v!(0));
}

// ---------------------------------------------------------------------------
// `BasePartnerMergeAutomaticWizard`.
// ---------------------------------------------------------------------------

method! {
    /// The stand-in of the base `_get_summable_fields` (the base addon's
    /// merge wizard).
    pub async fn base_summable_fields(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        accept_all(args, kwargs)?;
        Ok(Ret::Value(v!(["name"])))
    }
}

#[tokio::test]
async fn test_get_summable_fields_extends_super() {
    let mut class = wizard_class(
        "base.partner.merge.automatic.wizard",
        ModelMeta::extending(&["base.partner.merge.automatic.wizard"]).transient(),
        BasePartnerMergeAutomaticWizard.fields(),
        BasePartnerMergeAutomaticWizard.methods(),
    );
    // the chain: the unit implementation first, then the base stand-in
    let chain = vec![
        Method::new("_get_summable_fields", super::partner_merge::_get_summable_fields),
        Method::new("_get_summable_fields", base_summable_fields),
    ];
    class.methods.insert("_get_summable_fields".to_string(), Arc::new(MethodChain::from_methods(chain)));

    let mut registry = Registry::init("test_partner_merge", Vec::new());
    registry.set_model("base.partner.merge.automatic.wizard", Arc::new(class));
    let env = Environment::new(Cursor::null("test_partner_merge"), SUPERUSER_ID, Object::new(), true, Arc::new(registry))
        .expect("fixture environment");
    let class = env
        .registry()
        .get_model("base.partner.merge.automatic.wizard")
        .expect("wizard class");
    let wizard = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);

    let fields = value_of(call(&wizard, "_get_summable_fields", &[]).await.unwrap(), "_get_summable_fields");
    assert_eq!(fields, v!(["name", "customer_rank", "supplier_rank"]));
}
