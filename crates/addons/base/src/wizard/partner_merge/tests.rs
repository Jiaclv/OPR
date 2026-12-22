//! Tests of the pure logic ported by unit base-partner-merge.
//!
//! `odoo/addons/base/tests/test_wizard_base_partner_merge.py` is a
//! `TransactionCase` suite: every one of its cases needs PostgreSQL, so none
//! of them can run here. The expectations below come from the Python source
//! itself (`base_partner_merge.py`): the SQL text `_generate_query` builds,
//! the criteria `_compute_selected_groupby` collects, the model mapping
//! `_compute_models` returns, the ordering `_get_ordered_partner` computes
//! (the one `test_merge_partner_archived` relies on), the command triples of
//! `odoo/orm/commands.py` and the `literal_eval` round trip of `aggr_ids`.

use std::sync::Arc;

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;
use odoo_tools::sql::{SQL, SqlArg};

use super::actions::{default_get, literal_eval};
use super::query::generate_query;
use super::update::sql_format_named;
use super::{command_link, command_set, sql_eq_str, ret_records, ret_value, BasePartnerMergeAutomaticWizard};

// ---------------------------------------------------------------------------
// The no-database fixture: the two wizard models, the way the registry would
// compose them (fields + the methods under test).
// ---------------------------------------------------------------------------

/// Register the methods of the wizard unit on a model class.
fn register_methods(class: &mut ModelClass) {
    for method in BasePartnerMergeAutomaticWizard.methods() {
        let chain = Arc::new(MethodChain::from_methods(vec![method]));
        class.methods.insert(chain.get(0).expect("non-empty chain").name.to_string(), chain);
    }
}

/// Add a field to a class, the way the registry setup would resolve it.
fn add_field(class: &mut ModelClass, field: FieldDef) {
    let name = field.name.clone();
    let mut field = field;
    field.setup_attrs(class.name.as_str(), &name);
    class.fields.insert(name, field);
}

/// The `base.partner.merge.automatic.wizard` class with its fields, on a
/// registry holding only this model (plus the optional extras the tests ask
/// for).
fn wizard_fixture(extra_models: &[&str]) -> (Environment, Arc<ModelClass>) {
    let mut class = ModelClass::new(
        "base.partner.merge.automatic.wizard",
        ModelMeta::new("base.partner.merge.automatic.wizard"),
    );
    add_field(&mut class, FieldDef::id());
    for field in BasePartnerMergeAutomaticWizard.fields() {
        add_field(&mut class, field);
    }
    register_methods(&mut class);
    let mut registry = Registry::init("test_partner_merge_fixture", Vec::new());
    registry.set_model("base.partner.merge.automatic.wizard", Arc::new(class.clone()));
    for extra in extra_models {
        let mut extra_class = ModelClass::new(*extra, ModelMeta::new(*extra));
        add_field(&mut extra_class, FieldDef::id());
        add_field(&mut extra_class, FieldDef::many2one("partner_id", "res.partner"));
        registry.set_model(*extra, Arc::new(extra_class));
    }
    (Environment::null_cursor(Arc::new(registry)), Arc::new(class))
}

/// A wizard record with cached values (no database is involved: the values
/// live in the cache of the environment, the way `create` would leave them
/// after applying the defaults).
async fn wizard_record(env: &Environment, class: &Arc<ModelClass>, values: Object) -> Records {
    let recs = Records::new(env.clone(), Arc::clone(class), ());
    recs.new_record(values, None, None).await.expect("new record")
}

/// Call a method of the fixture by name, like the RPC layer or a sibling unit
/// would.
async fn call(recs: &Records, method_name: &str, args: &[Value]) -> OdooResult<Ret> {
    recs.call(method_name, args, &Object::new()).await
}

// ---------------------------------------------------------------------------
// `_generate_query` (base_partner_merge.py:529) -- the SQL text the Python
// source builds.
// ---------------------------------------------------------------------------

/// The rendered SQL for `fields=['email']`, `maximum_group=100`. The
/// identifiers stay as `SQL.identifier` wrote them: the `lower(...)` branch
/// never triggers in the Python source (`SQL.__eq__` refuses non-SQL values).
#[test]
fn test_generate_query_email() {
    let sql = generate_query(&["email".to_string()], 100).unwrap();
    let (code, params) = sql.sql_tuple();
    let rendered = odoo::sql_db::mogrify(&code, &params).unwrap();
    let expected = r#"SELECT min(id), array_agg(id)
            FROM res_partner
            WHERE "email" IS NOT NULL
            GROUP BY "email"
            HAVING COUNT(*) >= 2
            ORDER BY min(id)
            LIMIT 100
            "#;
    assert_eq!(rendered, expected);
    assert_eq!(params, vec![Value::Int(100)]);
}

/// `maximum_group=0` (a falsy value): Python composes `SQL()` -- no LIMIT, and
/// the parameter list stays empty.
#[test]
fn test_generate_query_no_limit() {
    let sql = generate_query(&["email".to_string()], 0).unwrap();
    let (code, params) = sql.sql_tuple();
    assert!(params.is_empty());
    let rendered = odoo::sql_db::mogrify(&code, &params).unwrap();
    assert!(!rendered.contains("LIMIT"), "{rendered}");
    assert!(rendered.contains("WHERE \"email\" IS NOT NULL"), "{rendered}");
}

/// Several fields: the group-by list keeps the order of `fields`, and only
/// `email` / `name` / `vat` get an `IS NOT NULL` criterion.
#[test]
fn test_generate_query_multiple_fields() {
    let fields = ["email".to_string(), "vat".to_string(), "is_company".to_string()];
    let sql = generate_query(&fields, 100).unwrap();
    let (code, params) = sql.sql_tuple();
    let rendered = odoo::sql_db::mogrify(&code, &params).unwrap();
    assert!(rendered.contains("GROUP BY \"email\", \"vat\", \"is_company\""), "{rendered}");
    assert!(rendered.contains("WHERE \"email\" IS NOT NULL AND \"vat\" IS NOT NULL"), "{rendered}");
    // the Python source never applies `lower()` / `replace(...)` here: the
    // comparisons `SQL.identifier(field) in ['email', 'name']` are always
    // False there (`SQL.__eq__` refuses non-SQL values)
    assert!(!rendered.contains("lower("), "{rendered}");
    assert!(!rendered.contains("replace("), "{rendered}");
    assert_eq!(params, vec![Value::Int(100)]);
}

/// The `SQL.__eq__`-vs-string semantics the port reproduces (tools/sql.py:100):
/// always `False`, whatever the name.
#[test]
fn test_sql_eq_str_is_always_false() {
    let field = SQL::identifier("email").unwrap();
    assert!(!sql_eq_str(&field, "email"));
    assert!(!sql_eq_str(&field, "name"));
    assert!(!sql_eq_str(&field, "vat"));
}

// ---------------------------------------------------------------------------
// `_compute_selected_groupby` (base_partner_merge.py:569).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_compute_selected_groupby() {
    let (env, class) = wizard_fixture(&[]);
    // group_by_email checked (the others are false, as created by the wizard)
    let wizard = wizard_record(
        &env,
        &class,
        vals! {
            "group_by_email": true,
            "group_by_name": false,
            "group_by_is_company": false,
            "group_by_vat": false,
            "group_by_parent_id": false,
        },
    )
    .await;
    let groups = call(&wizard, "_compute_selected_groupby", &[]).await.unwrap();
    assert_eq!(ret_value(groups, "_compute_selected_groupby").unwrap(), v!(["email"]));
}

#[tokio::test]
async fn test_compute_selected_groupby_several() {
    let (env, class) = wizard_fixture(&[]);
    // several criteria: the fields of `self._fields` in definition order
    let wizard = wizard_record(
        &env,
        &class,
        vals! {
            "group_by_email": false,
            "group_by_name": true,
            "group_by_is_company": false,
            "group_by_vat": true,
            "group_by_parent_id": false,
        },
    )
    .await;
    let groups = call(&wizard, "_compute_selected_groupby", &[]).await.unwrap();
    assert_eq!(ret_value(groups, "_compute_selected_groupby").unwrap(), v!(["name", "vat"]));
}

#[tokio::test]
async fn test_compute_selected_groupby_requires_a_filter() {
    let (env, class) = wizard_fixture(&[]);
    // nothing checked: UserError("You have to specify a filter for your selection.")
    let wizard = wizard_record(
        &env,
        &class,
        vals! {
            "group_by_email": false,
            "group_by_name": false,
            "group_by_is_company": false,
            "group_by_vat": false,
            "group_by_parent_id": false,
        },
    )
    .await;
    let err = call(&wizard, "_compute_selected_groupby", &[]).await.unwrap_err();
    assert!(err.is_user_error(), "{err}");
    assert_eq!(err.to_string(), "You have to specify a filter for your selection.");
}

// ---------------------------------------------------------------------------
// `_compute_models` (base_partner_merge.py:607).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_compute_models_without_journal_items() {
    let (env, class) = wizard_fixture(&[]);
    // `account.move.line` is not in the registry: only the contact exclusion applies
    let wizard = wizard_record(&env, &class, vals! {"exclude_contact": true, "exclude_journal_item": true}).await;
    let mapping = call(&wizard, "_compute_models", &[]).await.unwrap();
    assert_eq!(ret_value(mapping, "_compute_models").unwrap(), v!({"res.users": "partner_id"}));
}

#[tokio::test]
async fn test_compute_models_with_journal_items() {
    let (env, class) = wizard_fixture(&["account.move.line"]);
    // `account.move.line` exists and the option is checked
    let wizard = wizard_record(&env, &class, vals! {"exclude_contact": true, "exclude_journal_item": true}).await;
    let mapping = call(&wizard, "_compute_models", &[]).await.unwrap();
    assert_eq!(
        ret_value(mapping, "_compute_models").unwrap(),
        v!({"res.users": "partner_id", "account.move.line": "partner_id"}),
    );
}

#[tokio::test]
async fn test_compute_models_empty() {
    let (env, class) = wizard_fixture(&[]);
    let wizard = wizard_record(&env, &class, vals! {"exclude_contact": false, "exclude_journal_item": false}).await;
    let mapping = call(&wizard, "_compute_models", &[]).await.unwrap();
    assert_eq!(ret_value(mapping, "_compute_models").unwrap(), v!({}));
}

// ---------------------------------------------------------------------------
// `_get_ordered_partner` (base_partner_merge.py:598) -- the ordering
// `test_merge_partner_archived` relies on.
// ---------------------------------------------------------------------------

/// A `res.partner` class with the two fields the sort key reads, next to the
/// wizard class (`_get_ordered_partner` is a method of the wizard).
fn partner_fixture(env_name: &str) -> (Environment, Arc<ModelClass>, Arc<ModelClass>) {
    let mut partner_class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    add_field(&mut partner_class, FieldDef::id());
    add_field(&mut partner_class, FieldDef::boolean("active"));
    add_field(&mut partner_class, FieldDef::datetime("create_date"));
    let mut wizard_class = ModelClass::new(
        "base.partner.merge.automatic.wizard",
        ModelMeta::new("base.partner.merge.automatic.wizard"),
    );
    add_field(&mut wizard_class, FieldDef::id());
    register_methods(&mut wizard_class);
    let mut registry = Registry::init(env_name, Vec::new());
    registry.set_model("res.partner", Arc::new(partner_class.clone()));
    registry.set_model("base.partner.merge.automatic.wizard", Arc::new(wizard_class.clone()));
    (Environment::null_cursor(Arc::new(registry)), Arc::new(partner_class), Arc::new(wizard_class))
}

/// Partner records with cached `active`/`create_date` values, the way a
/// `browse` of stored records would expose them. A `None` create_date stands
/// for the unset datetime field (Python reads it as `False`).
async fn partners_with(env: &Environment, class: &Arc<ModelClass>, values: &[(i64, bool, Option<&str>)]) -> Records {
    let recs = Records::new(env.clone(), Arc::clone(class), ());
    let active_field = class.get_field("active").unwrap().clone();
    let create_date_field = class.get_field("create_date").unwrap().clone();
    for (id, active, create_date) in values {
        let record = recs.browse(vec![Id::Db(*id)]);
        record.env().cache().set(&record, &active_field, Value::from(*active), false).await.unwrap();
        let value = match create_date {
            Some(text) => Value::from(odoo::value::parse_datetime(text).expect("a naive datetime")),
            None => Value::Bool(false),
        };
        record.env().cache().set(&record, &create_date_field, value, false).await.unwrap();
    }
    recs.browse(values.iter().map(|(id, _, _)| Id::Db(*id)).collect::<Vec<_>>())
}

/// `_get_ordered_partner(partner_ids)`, called on a wizard record of the
/// fixture, parsed to the ids.
async fn ordered_ids(wizard: &Records, partner_ids: Vec<i64>) -> OdooResult<Vec<Id>> {
    let ordered = ret_records(
        call(wizard, "_get_ordered_partner", &[Value::from_vec(partner_ids)]).await?,
        "_get_ordered_partner",
    )?;
    Ok(ordered.ids().to_vec())
}

#[tokio::test]
async fn test_get_ordered_partner_inactive_first() {
    let (env, partner_class, wizard_class) = partner_fixture("test_partner_merge_partner_fixture");
    let wizard = wizard_record(&env, &wizard_class, Object::new()).await;
    // distinct create dates: reverse=True puts the inactive partner first,
    // then the active ones from the latest to the earliest
    let partners = partners_with(
        &env,
        &partner_class,
        &[
            (1, true, Some("2024-01-01 10:00:00")),
            (2, true, Some("2024-01-02 10:00:00")),
            (3, false, Some("2024-01-03 10:00:00")),
        ],
    )
    .await;
    let ids: Vec<i64> = partners.int_ids().unwrap();
    assert_eq!(ordered_ids(&wizard, ids).await.unwrap(), vec![Id::Db(3), Id::Db(2), Id::Db(1)]);
}

#[tokio::test]
async fn test_get_ordered_partner_equal_dates_keep_order() {
    let (env, partner_class, wizard_class) = partner_fixture("test_partner_merge_partner_fixture_equal");
    let wizard = wizard_record(&env, &wizard_class, Object::new()).await;
    // the situation of `test_merge_partner_archived`: p1, p2 created in the
    // same instant (the same create_date) and an archived p3 -- the stable sort
    // keeps [p1, p2] after p3, so the destination partner (the last one) is p2
    let partners = partners_with(
        &env,
        &partner_class,
        &[(1, true, Some("2024-01-01 10:00:00")), (2, true, Some("2024-01-01 10:00:00")), (3, false, Some("2024-01-01 10:00:00"))],
    )
    .await;
    let ids: Vec<i64> = partners.int_ids().unwrap();
    let ordered = ordered_ids(&wizard, ids).await.unwrap();
    assert_eq!(ordered, vec![Id::Db(3), Id::Db(1), Id::Db(2)]);
    assert_eq!(ordered.last().unwrap(), &Id::Db(2));
}

/// A falsy create_date falls back on `datetime.datetime(1970, 1, 1)`, which
/// sorts before every real date.
#[tokio::test]
async fn test_get_ordered_partner_falsy_create_date() {
    let (env, partner_class, wizard_class) = partner_fixture("test_partner_merge_partner_fixture_epoch");
    let wizard = wizard_record(&env, &wizard_class, Object::new()).await;
    let partners = partners_with(
        &env,
        &partner_class,
        &[(1, true, None), (2, true, Some("2024-01-01 10:00:00"))],
    )
    .await;
    let ids: Vec<i64> = partners.int_ids().unwrap();
    // reverse order: the real date first, then the epoch one
    assert_eq!(ordered_ids(&wizard, ids).await.unwrap(), vec![Id::Db(2), Id::Db(1)]);
}

// ---------------------------------------------------------------------------
// `literal_eval` of `aggr_ids` (base_partner_merge.py:636, 720, 765) -- the
// char field stores the stringified list of ids (`str(partners.ids)` in
// Python, the Display of the value here).
// ---------------------------------------------------------------------------

#[test]
fn test_literal_eval_of_aggr_ids() {
    // `_process_query` stores `partners.ids`: `[1, 2, 3]`
    let stored = Value::from_vec(vec![Value::Int(1), Value::Int(2), Value::Int(3)]).to_string();
    assert_eq!(stored, "[1, 2, 3]");
    let parsed = literal_eval(&Value::from(stored)).unwrap();
    assert_eq!(parsed, Value::from_vec(vec![Value::Int(1), Value::Int(2), Value::Int(3)]));
    // a single id
    let stored = Value::from_vec(vec![Value::Int(7)]).to_string();
    assert_eq!(stored, "[7]");
    let parsed = literal_eval(&Value::from(stored)).unwrap();
    assert_eq!(parsed.to_ids().unwrap(), vec![7]);
}

// ---------------------------------------------------------------------------
// The command triples (`Command.set` / `Command.link`, orm/commands.py:99-126).
// ---------------------------------------------------------------------------

#[test]
fn test_command_triples() {
    // `Command.set(ids)` == (6, 0, ids) -- a Python tuple
    assert_eq!(
        command_set(vec![1, 2]),
        Value::Tuple(vec![v!(6), v!(0), Value::from_vec(vec![Value::Int(1), Value::Int(2)])]),
    );
    assert_eq!(command_set(vec![]), Value::Tuple(vec![v!(6), v!(0), Value::from_vec(Vec::<Value>::new())]));
    // `Command.link(id)` == (4, id, 0)
    assert_eq!(command_link(42), Value::Tuple(vec![v!(4), v!(42), v!(0)]));
}

// ---------------------------------------------------------------------------
// `sql_format_named` -- the named-argument composition of the UPDATE queries
// (the port's `SQL::format_named` takes plain `Value` parameters only).
// ---------------------------------------------------------------------------

#[test]
fn test_sql_format_named_splices_identifiers_and_values() {
    let sql = sql_format_named(
        "UPDATE %(table)s SET %(column)s = %(dst_record_id)s WHERE %(column)s = ANY(%(src_record_ids)s)",
        &[
            ("table", SqlArg::Sql(SQL::identifier("res_users").unwrap())),
            ("column", SqlArg::Sql(SQL::identifier("partner_id").unwrap())),
            ("dst_record_id", SqlArg::Value(Value::Int(7))),
            ("src_record_ids", SqlArg::Value(Value::from_vec(vec![Value::Int(1), Value::Int(2)]))),
        ],
    )
    .unwrap();
    let (code, params) = sql.sql_tuple();
    let rendered = odoo::sql_db::mogrify(&code, &params).unwrap();
    assert_eq!(
        rendered,
        "UPDATE \"res_users\" SET \"partner_id\" = 7 WHERE \"partner_id\" = ANY(ARRAY[1, 2])",
        "{rendered}",
    );
}

#[test]
fn test_sql_format_named_repeated_placeholders() {
    // the unique-key UPDATE of `_update_foreign_keys_generic` repeats its
    // placeholders; every occurrence becomes its own positional argument
    let sql = sql_format_named(
        "SELECT 1 FROM %(table)s as a JOIN %(table)s as b ON a.%(value)s = b.%(value)s",
        &[
            ("table", SqlArg::Sql(SQL::identifier("t").unwrap())),
            ("value", SqlArg::Sql(SQL::identifier("c").unwrap())),
        ],
    )
    .unwrap();
    let (code, params) = sql.sql_tuple();
    assert!(params.is_empty(), "{params:?}");
    assert_eq!(code, "SELECT 1 FROM \"t\" as a JOIN \"t\" as b ON a.\"c\" = b.\"c\"");
}

#[test]
fn test_sql_format_named_missing_argument() {
    let err = sql_format_named("SELECT %(missing)s", &[]);
    assert!(err.is_err());
}

// ---------------------------------------------------------------------------
// `default_get` (base_partner_merge.py:40) -- the active_ids branch, on a
// fixture whose super() returns the requested field names only (the base
// `default_get` of the ORM needs the database).
// ---------------------------------------------------------------------------

method! {
    /// The stand-in of `BaseModel.default_get` for the fixture: an entry per
    /// requested field, as the base implementation would fill them.
    pub async fn base_default_get(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.opt("fields")?.unwrap_or_default();
        p.done()?;
        let mut res = Object::new();
        for name in &fields {
            res.insert(name.clone(), Value::Null);
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

/// The wizard fixture with a `default_get` chain of [the unit's
/// implementation, the fake base one], and an environment whose context
/// carries the given `active_model` / `active_ids`. The `res.partner` class is
/// registered too, for the `_get_ordered_partner` call of the
/// `dst_partner_id` branch.
fn default_get_fixture(active_model: Option<&str>, active_ids: Option<Vec<i64>>) -> (Environment, Arc<ModelClass>) {
    let mut wizard_class = ModelClass::new(
        "base.partner.merge.automatic.wizard",
        ModelMeta::new("base.partner.merge.automatic.wizard"),
    );
    add_field(&mut wizard_class, FieldDef::id());
    for field in BasePartnerMergeAutomaticWizard.fields() {
        add_field(&mut wizard_class, field);
    }
    register_methods(&mut wizard_class);
    // the chain of default_get: the unit implementation first (most-derived),
    // then the fake base implementation
    let chain = vec![Method::new("default_get", default_get), Method::new("default_get", base_default_get)];
    wizard_class
        .methods
        .insert("default_get".to_string(), Arc::new(MethodChain::from_methods(chain)));

    let mut partner_class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    add_field(&mut partner_class, FieldDef::id());
    add_field(&mut partner_class, FieldDef::boolean("active"));
    add_field(&mut partner_class, FieldDef::datetime("create_date"));

    let mut registry = Registry::init("test_partner_merge_default_get", Vec::new());
    registry.set_model("base.partner.merge.automatic.wizard", Arc::new(wizard_class.clone()));
    registry.set_model("res.partner", Arc::new(partner_class));

    let mut context = Object::new();
    if let Some(model) = active_model {
        context.insert("active_model".to_string(), v!(model));
    }
    if let Some(ids) = active_ids {
        context.insert("active_ids".to_string(), Value::from_vec(ids));
    }
    let env = Environment::new(Cursor::null("test_partner_merge_default_get"), 1, context, true, Arc::new(registry))
        .expect("fixture environment");
    let class = env.registry().get_model("base.partner.merge.automatic.wizard").unwrap();
    (env, class)
}

#[tokio::test]
async fn test_default_get_without_active_partners() {
    let (env, class) = default_get_fixture(None, None);
    let wizard = wizard_record(&env, &class, Object::new()).await;
    let ret = call(&wizard, "default_get", &[v!(["state", "partner_ids", "dst_partner_id"])]).await.unwrap();
    let res = ret_value(ret, "default_get").unwrap();
    // no active_model/active_ids in the context: the super result is returned
    // untouched (the Python body only runs under the `if`; the fake base
    // returns an entry per requested field)
    assert!(res.get("state").map(Value::is_null).unwrap_or(false), "{res}");
    assert!(res.get("partner_ids").map(Value::is_null).unwrap_or(false), "{res}");
    assert!(res.get("dst_partner_id").map(Value::is_null).unwrap_or(false), "{res}");
}

#[tokio::test]
async fn test_default_get_with_active_partners() {
    let (env, class) = default_get_fixture(Some("res.partner"), Some(vec![1, 2, 3]));
    let wizard = wizard_record(&env, &class, Object::new()).await;
    let ret = call(&wizard, "default_get", &[v!(["state", "partner_ids"])]).await.unwrap();
    let res = ret_value(ret, "default_get").unwrap();
    // `state` -> 'selection'
    assert_eq!(res.get("state").and_then(Value::as_str), Some("selection"));
    // `partner_ids` -> [Command.set(active_ids)]
    let partner_ids = res.get("partner_ids").and_then(Value::as_array).expect("partner_ids list");
    assert_eq!(partner_ids.len(), 1);
    assert_eq!(partner_ids[0], command_set(vec![1, 2, 3]));
}

/// The `dst_partner_id` computation of `default_get` (base_partner_merge.py:49):
/// `self._get_ordered_partner(active_ids)[-1].id`, evaluated against cached
/// partner values like `test_merge_partner_archived` creates them.
#[tokio::test]
async fn test_default_get_dst_partner_id() {
    let (env, class) = default_get_fixture(Some("res.partner"), Some(vec![1, 2]));
    let wizard = wizard_record(&env, &class, Object::new()).await;
    // p1, p2 active with the same create_date, like `test_merge_partner_archived`:
    // the destination partner is p2 (the last ordered one)
    let partner_class = env.registry().get_model("res.partner").unwrap();
    partners_with(&env, &partner_class, &[(1, true, Some("2024-01-01 10:00:00")), (2, true, Some("2024-01-01 10:00:00"))]).await;

    let ret = call(&wizard, "default_get", &[v!(["dst_partner_id"])]).await.unwrap();
    let res = ret_value(ret, "default_get").unwrap();
    assert_eq!(res.get("dst_partner_id").cloned().unwrap(), v!(2));
}
