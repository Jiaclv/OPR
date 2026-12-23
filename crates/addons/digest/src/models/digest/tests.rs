//! Tests of the `digest.py` port (unit digest-mdl-digest): the registration
//! of the `DigestDigest` class and the pure KPI/periodicity computations.

use std::sync::Arc;

use chrono::{NaiveDate, NaiveDateTime};
use odoo::init::SUPERUSER_ID;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::registry::Registry;

// `tests` is declared inside `digest_digest.rs`: `super` is that module.
use super::*;

/// A `digest.digest` class with the KPI fields, and a database-less
/// environment for it (`Cursor::null`: every statement succeeds, queries
/// return no rows — the seeded values of the tests come from the cache).
fn fixture() -> (Environment, ModelClass) {
    let mut registry = Registry::init("digest_test_db", Vec::new());
    let mut class = ModelClass::new("digest.digest", ModelMeta::new("digest.digest"));
    class.fields.insert("id".into(), odoo_orm::fields::FieldDef::id());
    let seed = |registry_fields: &mut odoo_orm::model_class::ModelClass,
                name: &str,
                field: odoo_orm::fields::FieldDef| {
        let mut field = field;
        field.setup_attrs("digest.digest", name);
        registry_fields.fields.insert(name.to_string(), field);
    };
    seed(&mut class, "name", odoo_orm::fields::FieldDef::char("name"));
    seed(&mut class, "kpi_res_users_connected", odoo_orm::fields::FieldDef::boolean("kpi_res_users_connected"));
    seed(&mut class, "kpi_mail_message_total", odoo_orm::fields::FieldDef::boolean("kpi_mail_message_total"));
    seed(&mut class, "x_kpi_custom", odoo_orm::fields::FieldDef::boolean("x_kpi_custom"));
    seed(&mut class, "is_subscribed", odoo_orm::fields::FieldDef::boolean("is_subscribed"));
    seed(&mut class, "available_fields", odoo_orm::fields::FieldDef::char("available_fields"));
    class.methods.insert(
        "_compute_available_fields".into(),
        Arc::new(MethodChain::from_methods(vec![odoo_orm::method::Method::new(
            "_compute_available_fields",
            _compute_available_fields,
        )])),
    );
    registry.set_model("digest.digest", Arc::new(class));
    let env = Environment::new(
        Cursor::null("digest_test_db"),
        SUPERUSER_ID,
        Object::new(),
        true,
        Arc::new(registry),
    )
    .expect("null-cursor environment");
    let class = env.registry().get_model("digest.digest").expect("digest.digest registered").clone();
    (env, (*class).clone())
}

// ---------------------------------------------------------------------------
// Registration
// ---------------------------------------------------------------------------

#[test]
fn test_meta_and_fields_match_the_python_definitions() {
    let def = DigestDigest;
    assert_eq!(def.module(), "digest");
    let meta = def.meta();
    assert_eq!(meta.name.as_deref(), Some("digest.digest"));
    assert_eq!(meta.description.as_deref(), Some("Digest"));
    let fields = def.fields();
    let field_names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        field_names,
        vec![
            "name",
            "user_ids",
            "periodicity",
            "next_run_date",
            "currency_id",
            "company_id",
            "available_fields",
            "is_subscribed",
            "state",
            "kpi_res_users_connected",
            "kpi_res_users_connected_value",
            "kpi_mail_message_total",
            "kpi_mail_message_total_value",
        ]
    );
    let field_of = |name: &str| fields.iter().find(|f| f.name == name).expect("field");
    // name = fields.Char(string='Name', required=True, translate=True)
    assert_eq!(field_of("name").string.as_deref(), Some("Name"));
    assert_eq!(field_of("name").required, Some(true));
    // periodicity default 'daily', required
    assert_eq!(field_of("periodicity").required, Some(true));
    // currency_id = fields.Many2one(related="company_id.currency_id", readonly=False)
    assert_eq!(field_of("currency_id").related.as_deref(), Some("company_id.currency_id"));
    assert_eq!(field_of("currency_id").readonly, Some(false));
    // state readonly, default 'activated'
    assert_eq!(field_of("state").readonly, Some(true));
    // the two KPI value fields are computes
    assert_eq!(
        field_of("kpi_res_users_connected_value").compute.as_ref().and_then(|spec| spec.as_name()),
        Some("_compute_kpi_res_users_connected_value"),
    );
    // the selection tables
    let odoo_orm::fields::FieldArgs::Selection { selection: Some(odoo_orm::fields::SelectionSpec::Static(periodicity)), .. } =
        &field_of("periodicity").args
    else {
        panic!("periodicity has a static selection");
    };
    assert_eq!(periodicity.len(), 4);
    assert_eq!(periodicity[0], ("daily".to_string(), "Daily".to_string()));
    assert_eq!(periodicity[3], ("quarterly".to_string(), "Quarterly".to_string()));
}

#[test]
fn test_methods_match_the_python_definitions() {
    let methods = DigestDigest.methods();
    let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
    // the `def` order of digest.py; `_default_company_id` is the named default
    // of `company_id`, not a Python `def`
    assert_eq!(
        names,
        vec![
            "_compute_is_subscribed",
            "_compute_available_fields",
            "_get_kpi_compute_parameters",
            "_raise_if_not_member_of",
            "_compute_kpi_res_users_connected_value",
            "_compute_kpi_mail_message_total_value",
            "_onchange_periodicity",
            "create",
            "action_subscribe",
            "_action_subscribe_users",
            "action_unsubscribe",
            "_action_unsubscribe_users",
            "action_activate",
            "action_deactivate",
            "action_set_periodicity",
            "action_send",
            "action_send_manual",
            "_action_send",
            "_action_send_to_user",
            "action_launch_test_wizard",
            "_cron_send_digest_email",
            "_get_unsubscribe_token",
            "_compute_kpis",
            "_compute_tips",
            "_compute_preferences",
            "_get_next_run_date",
            "_compute_timeframes",
            "_calculate_kpi",
            "_get_company_field",
            "_get_all_kpi_fields",
            "_get_kpi_custom_settings",
            "_get_margin_value",
            "_check_daily_logs",
            "_get_next_periodicity",
            "_format_currency_amount",
            "_default_company_id",
        ]
    );
    let flags_of = |name: &str| {
        methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).expect("method")
    };
    // @api.depends('user_ids')
    assert_eq!(flags_of("_compute_is_subscribed").depends, vec!["user_ids".to_string()]);
    // @api.onchange('periodicity')
    assert_eq!(flags_of("_onchange_periodicity").onchange, vec!["periodicity".to_string()]);
    // @api.model_create_multi
    assert!(flags_of("create").create_multi);
    // @api.model
    assert!(flags_of("_cron_send_digest_email").model);
    assert!(flags_of("_get_all_kpi_fields").model);
    assert!(flags_of("_get_kpi_custom_settings").model);
    // the other methods carry no decorator
    assert!(!flags_of("action_send").model);
    assert!(!flags_of("_compute_kpis").model);
    assert!(!flags_of("_calculate_kpi").model);
    assert!(!flags_of("_format_currency_amount").model);
}

#[test]
fn test_defs_lists_the_four_python_files_in_order() {
    // the entry module's `defs()` (`super::super` = the `digest` module both in
    // the unit scratch crate and in the real crate)
    let defs = super::super::defs();
    let metas: Vec<Option<String>> = defs.iter().map(|def| def.meta().name).collect();
    // digest.py (defines digest.digest), digest_tip.py, res_config_settings.py
    // (pure `_inherit` extension), res_users.py (pure `_inherit` extension)
    assert_eq!(
        metas,
        vec![
            Some("digest.digest".to_string()),
            Some("digest.tip".to_string()),
            None,
            None,
        ]
    );
    let inherits: Vec<Vec<String>> = defs.iter().map(|def| def.meta().inherit.clone()).collect();
    assert_eq!(inherits[2], vec!["res.config.settings".to_string()]);
    assert_eq!(inherits[3], vec!["res.users".to_string()]);
    // the res.config.settings extension stays transient
    assert!(defs[2].meta().transient);
}

// ---------------------------------------------------------------------------
// Pure computations
// ---------------------------------------------------------------------------

#[test]
fn test_get_next_run_date_impl() {
    let today = NaiveDate::from_ymd_opt(2026, 1, 31).expect("date");
    assert_eq!(get_next_run_date_impl("daily", today).unwrap(), NaiveDate::from_ymd_opt(2026, 2, 1).unwrap());
    assert_eq!(get_next_run_date_impl("weekly", today).unwrap(), NaiveDate::from_ymd_opt(2026, 2, 7).unwrap());
    // a monthly delta on the 31st clamps to the last day of the month
    assert_eq!(get_next_run_date_impl("monthly", today).unwrap(), NaiveDate::from_ymd_opt(2026, 2, 28).unwrap());
    assert_eq!(get_next_run_date_impl("quarterly", today).unwrap(), NaiveDate::from_ymd_opt(2026, 4, 30).unwrap());
    // any other value takes the `else` branch (months=3)
    assert_eq!(get_next_run_date_impl("", today).unwrap(), NaiveDate::from_ymd_opt(2026, 4, 30).unwrap());
}

#[test]
fn test_get_next_periodicity_impl() {
    assert_eq!(get_next_periodicity_impl("daily"), ("weekly", "weekly"));
    assert_eq!(get_next_periodicity_impl("weekly"), ("monthly", "monthly"));
    // daily->weekly->monthly->quarterly: everything else lands on quarterly
    assert_eq!(get_next_periodicity_impl("monthly"), ("quarterly", "quarterly"));
    assert_eq!(get_next_periodicity_impl("quarterly"), ("quarterly", "quarterly"));
}

#[test]
fn test_compute_timeframes_impl() {
    let start = NaiveDateTime::parse_from_str("2026-01-15 12:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
    let timeframes = compute_timeframes_impl(start).unwrap();
    let rows = timeframes.as_slice().expect("three timeframes");
    assert_eq!(rows.len(), 3);
    // Last 24 hours: ((start - 1d, start), (start - 2d, start - 1d))
    let first = rows[0].as_slice().expect("pair");
    assert_eq!(first[0], v!("Last 24 hours"));
    let ranges = first[1].as_slice().expect("two ranges");
    let current = ranges[0].as_slice().expect("range");
    assert_eq!(
        current[0].as_datetime(),
        NaiveDateTime::parse_from_str("2026-01-14 12:00:00", "%Y-%m-%d %H:%M:%S").ok(),
    );
    assert_eq!(current[1].as_datetime(), Some(start));
    let previous = ranges[1].as_slice().expect("range");
    assert_eq!(
        previous[0].as_datetime(),
        NaiveDateTime::parse_from_str("2026-01-13 12:00:00", "%Y-%m-%d %H:%M:%S").ok(),
    );
    assert_eq!(
        previous[1].as_datetime(),
        NaiveDateTime::parse_from_str("2026-01-14 12:00:00", "%Y-%m-%d %H:%M:%S").ok(),
    );
    // Last 7 Days and Last 30 Days keep the same shape with the larger deltas
    let second = rows[1].as_slice().expect("pair");
    assert_eq!(second[0], v!("Last 7 Days"));
    let third = rows[2].as_slice().expect("pair");
    assert_eq!(third[0], v!("Last 30 Days"));
    let ranges = third[1].as_slice().expect("two ranges");
    let current = ranges[0].as_slice().expect("range");
    assert_eq!(
        current[0].as_datetime(),
        NaiveDateTime::parse_from_str("2025-12-15 12:00:00", "%Y-%m-%d %H:%M:%S").ok(),
    );
}

#[test]
fn test_format_currency_amount_impl() {
    // u'{pre}{0}{post}'.format(amount, pre=symbol if pre else '', post=...)
    assert_eq!(format_currency_amount_impl("1k", "before", "$"), "$1k");
    assert_eq!(format_currency_amount_impl("1k", "after", "$"), "1k$");
    // a currency without a symbol nor position
    assert_eq!(format_currency_amount_impl("1k", "", ""), "1k");
}

#[test]
fn test_kpi_wrong_fields() {
    // (is_cross_company | set(kpi_module)) - set(all_digest_fields)
    let all = vec!["kpi_mail_message_total".to_string(), "kpi_res_users_connected".to_string()];
    let cross = vec!["kpi_mail_message_total".to_string()];
    let module = vals! {"kpi_mail_message_total": "mail", "kpi_res_users_connected": "base"};
    assert!(kpi_wrong_fields(&cross, &module, &all).is_empty());
    // an unknown field in either table is reported once
    let cross = vec!["kpi_mail_message_total".to_string(), "x_kpi_unknown".to_string()];
    let module = vals! {"x_kpi_unknown": "mail", "kpi_other": "mail"};
    let wrong = kpi_wrong_fields(&cross, &module, &all);
    assert_eq!(wrong.len(), 2);
    assert!(wrong.contains(&"x_kpi_unknown".to_string()));
    assert!(wrong.contains(&"kpi_other".to_string()));
}

// ---------------------------------------------------------------------------
// KPI helpers (kpi.rs)
// ---------------------------------------------------------------------------

#[test]
fn test_get_company_field_impl() {
    assert_eq!(kpi::get_company_field_impl("res.users"), "company_ids");
    assert_eq!(kpi::get_company_field_impl("mail.message"), "company_id");
    assert_eq!(kpi::get_company_field_impl("res.partner"), "company_id");
}

#[test]
fn test_all_kpi_fields_of() {
    let (_env, class) = fixture();
    // registry order, only the boolean fields with a kpi prefix
    assert_eq!(
        kpi::all_kpi_fields_of(&class),
        vec![
            "kpi_res_users_connected".to_string(),
            "kpi_mail_message_total".to_string(),
            "x_kpi_custom".to_string(),
        ]
    );
}

#[test]
fn test_get_margin_value_impl() {
    // margin = float_round((float(value-previous_value) / previous_value or 1) * 100,
    //                      precision_digits=2)
    assert_eq!(kpi::get_margin_value_impl(12.0, 10.0).unwrap(), v!(20.0));
    assert_eq!(kpi::get_margin_value_impl(-12.0, -10.0).unwrap(), v!(20.0));
    // equal values and the zero cases stay at 0.0
    assert_eq!(kpi::get_margin_value_impl(10.0, 10.0).unwrap(), v!(0.0));
    assert_eq!(kpi::get_margin_value_impl(5.0, 0.0).unwrap(), v!(0.0));
    assert_eq!(kpi::get_margin_value_impl(0.0, 5.0).unwrap(), v!(0.0));
    assert_eq!(kpi::get_margin_value_impl(0.0, 0.0).unwrap(), v!(0.0));
    // a negative previous value: (value - previous) / previous * 100
    assert_eq!(
        kpi::get_margin_value_impl(0.0000001, -0.0000001).unwrap().to_f64().unwrap() as i64,
        -200,
    );
    // rounding to two digits: 1/3 -> 33.33
    let margin = kpi::get_margin_value_impl(4.0, 3.0).unwrap();
    assert_eq!(margin, v!(33.33));
}

#[test]
fn test_calculate_kpi_domain() {
    // base_domain = Domain([(date_field, '>=', start), (date_field, '<', end)])
    //                &= Domain(company_field, 'in', companies.ids)
    //                &= Domain(additional_domain)
    let domain = kpi::calculate_kpi_domain(
        "create_date",
        "2026-01-01 00:00:00",
        "2026-01-02 00:00:00",
        "company_id",
        &v!([1, 2]),
        None,
        false,
    )
    .unwrap();
    assert_eq!(
        domain,
        v!(["&", "&",
            v!(["create_date", ">=", "2026-01-01 00:00:00"]),
            v!(["create_date", "<", "2026-01-02 00:00:00"]),
            v!(["company_id", "in", v!([1, 2])]),
        ])
    );
    // is_cross_company drops the company leaf
    let domain = kpi::calculate_kpi_domain(
        "create_date",
        "2026-01-01 00:00:00",
        "2026-01-02 00:00:00",
        "company_id",
        &v!([1, 2]),
        Some(&v!([v!(["subtype_id", "=", 5])])),
        true,
    )
    .unwrap();
    assert_eq!(
        domain,
        v!(["&", "&",
            v!(["create_date", ">=", "2026-01-01 00:00:00"]),
            v!(["create_date", "<", "2026-01-02 00:00:00"]),
            v!(["subtype_id", "=", v!(5)]),
        ])
    );
    // a falsy additional domain is not appended (`if additional_domain:`)
    let domain = kpi::calculate_kpi_domain(
        "create_date",
        "2026-01-01 00:00:00",
        "2026-01-02 00:00:00",
        "company_id",
        &v!([1, 2]),
        Some(&Value::Bool(false)),
        false,
    )
    .unwrap();
    assert_eq!(
        domain,
        v!(["&", "&",
            v!(["create_date", ">=", "2026-01-01 00:00:00"]),
            v!(["create_date", "<", "2026-01-02 00:00:00"]),
            v!(["company_id", "in", v!([1, 2])]),
        ])
    );
}

// ---------------------------------------------------------------------------
// `_compute_available_fields` on the null-cursor environment
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_compute_available_fields() {
    let (env, _class) = fixture();
    let recs = env.model("digest.digest").browse(vec![1]);
    // seed the KPI flags (the compute reads exactly the kpi-prefixed booleans)
    for (name, value) in
        [("kpi_res_users_connected", true), ("kpi_mail_message_total", false), ("x_kpi_custom", true)]
    {
        let field = recs.class().get_field(name).expect("field").clone();
        env.cache().set(&recs, &field, Value::from(value), false).await.unwrap();
    }
    // the compute assigns the result; the record is protected like the
    // recompute machinery does, so the value lands in the cache
    let field = recs.class().get_field("available_fields").expect("field").clone();
    env.protecting(vec![(vec![field], recs.clone())], || async {
        recs.call("_compute_available_fields", &[], &Object::new()).await
    })
    .await
    .unwrap();
    assert_eq!(
        recs.get("available_fields").await.unwrap(),
        v!("kpi_res_users_connected_value, x_kpi_custom_value"),
    );
}
