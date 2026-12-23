//! Tests of the read-group formatting logic: the expectations follow the
//! Python behaviour (`_web_read_group_format` keeps the value keys and the
//! `__extra_domain` of the groupby formatters; the label patterns come from
//! `READ_GROUP_DISPLAY_FORMAT`). `web/tests/` has no database-free case for
//! these helpers, so the expected values are computed from the Python source
//! (e.g. babel `format_date(value, format='MMMM yyyy', locale='en_US')` =
//! "January 2023").

use std::sync::Arc;

use chrono::NaiveDate;

use super::*;
use crate::models::base_2::test_util;

fn fixture() -> (odoo_orm::environments::Environment, Arc<ModelClass>) {
    let env = test_util::fixture_env();
    let class = env.registry().get_model("test.model").expect("test.model registered");
    (env, class)
}

fn date(y: i32, m: u32, d: u32) -> Value {
    Value::Date(NaiveDate::from_ymd_opt(y, m, d).expect("valid date"))
}

/// The legacy domain list of a group dict, as the Python client receives it.
fn extra_domain(dict_group: &Object) -> Vec<Value> {
    dict_group
        .get("__extra_domain")
        .and_then(Value::as_slice)
        .map(<[Value]>::to_vec)
        .unwrap_or_default()
}

#[tokio::test]
async fn test_format_selection_groupby() {
    let (env, class) = fixture();
    let recs = Records::new(env, class, ());
    let groups = vec![
        Value::Tuple(vec![v!("draft"), v!(2)]),
        Value::Tuple(vec![v!("done"), v!(3)]),
    ];
    let result = web_read_group_format_impl(&recs, &["state".to_string()], &["__count".to_string()], &groups)
        .await
        .unwrap();

    assert_eq!(result.len(), 2);
    assert_eq!(result[0].get("state").and_then(Value::as_str), Some("draft"));
    assert_eq!(result[0].get("__count").and_then(Value::as_i64), Some(2));
    // Domain(state, '=', 'draft') in its legacy list form
    assert_eq!(extra_domain(&result[0]), vec![v!(["state", "=", "draft"])]);
    assert_eq!(result[1].get("state").and_then(Value::as_str), Some("done"));
    assert_eq!(result[1].get("__count").and_then(Value::as_i64), Some(3));
    assert_eq!(extra_domain(&result[1]), vec![v!(["state", "=", "done"])]);
    assert_eq!(result[0].get("__extra_domains"), None, "the helper key is popped");
}

#[tokio::test]
async fn test_format_empty_groups() {
    let (env, class) = fixture();
    let recs = Records::new(env, class, ());
    let result = web_read_group_format_impl(&recs, &["state".to_string()], &["__count".to_string()], &[])
        .await
        .unwrap();
    assert!(result.is_empty());
}

#[tokio::test]
async fn test_format_many2one_groupby() {
    let (env, class) = fixture();
    let recs = Records::new(env.clone(), class, ());
    // the display_name of the comodel record comes from its cache (no
    // database involved)
    let company = env.model("res.company").browse(5);
    test_util::seed_cache_value(&company, "display_name", v!("Company A")).await;

    let groups = vec![
        Value::Tuple(vec![v!(5), v!(2)]),
        Value::Tuple(vec![v!(false), v!(1)]),
    ];
    let result =
        web_read_group_format_impl(&recs, &["company_id".to_string()], &["__count".to_string()], &groups)
            .await
            .unwrap();

    assert_eq!(result.len(), 2);
    // the formatted value is the (id, display_name) pair, like Python's tuple
    let formatted = result[0].get("company_id").expect("formatted value");
    assert_eq!(formatted.idx(0).and_then(Value::as_i64), Some(5));
    assert_eq!(formatted.idx(1).and_then(Value::as_str), Some("Company A"));
    assert_eq!(result[0].get("__count").and_then(Value::as_i64), Some(2));
    assert_eq!(extra_domain(&result[0]), vec![v!(["company_id", "=", 5])]);
    // the empty group keeps False and the (company_id, '=', False) domain
    assert_eq!(result[1].get("company_id").map(Value::is_truthy), Some(false));
    assert_eq!(result[1].get("__count").and_then(Value::as_i64), Some(1));
    assert_eq!(extra_domain(&result[1]), vec![v!(["company_id", "=", false])]);
}

#[tokio::test]
async fn test_format_many2many_groupby() {
    let (env, class) = fixture();
    let recs = Records::new(env.clone(), class, ());
    let tag = env.model("res.company").browse(7);
    test_util::seed_cache_value(&tag, "display_name", v!("Tag")).await;

    let groups = vec![
        Value::Tuple(vec![v!(7), v!(1)]),
        Value::Tuple(vec![v!(false), v!(4)]),
    ];
    let result = web_read_group_format_impl(&recs, &["tag_ids".to_string()], &["__count".to_string()], &groups)
        .await
        .unwrap();

    let formatted = result[0].get("tag_ids").expect("formatted value");
    assert_eq!(formatted.idx(0).and_then(Value::as_i64), Some(7));
    assert_eq!(formatted.idx(1).and_then(Value::as_str), Some("Tag"));
    assert_eq!(extra_domain(&result[0]), vec![v!(["tag_ids", "=", 7])]);
    // Special case for many2many: the empty group uses 'not any'
    assert_eq!(extra_domain(&result[1]), vec![v!(["tag_ids", "not any", v!([])])]);
}

#[tokio::test]
async fn test_format_date_month_groupby() {
    let (env, class) = fixture();
    let recs = Records::new(env, class, ());
    // the values are date-trunc'd already (like `_read_group` returns them)
    let groups = vec![
        Value::Tuple(vec![date(2023, 1, 1), v!(2)]),
        Value::Tuple(vec![date(2023, 2, 1), v!(1)]),
        Value::Tuple(vec![v!(false), v!(3)]),
    ];
    let result =
        web_read_group_format_impl(&recs, &["date:month".to_string()], &["__count".to_string()], &groups)
            .await
            .unwrap();

    // babel format_date(2023-01-01, format='MMMM yyyy', locale='en_US')
    let formatted = result[0].get("date:month").expect("formatted value");
    assert_eq!(formatted.idx(0).and_then(Value::as_str), Some("2023-01-01"));
    assert_eq!(formatted.idx(1).and_then(Value::as_str), Some("January 2023"));
    // list(Domain.AND(...)): the prefix '&' for the two leaves
    assert_eq!(extra_domain(&result[0]), vec![
        v!("&"),
        v!(["date", ">=", "2023-01-01"]),
        v!(["date", "<", "2023-02-01"]),
    ]);
    // the falsy value is passed through with its domain
    assert_eq!(result[2].get("date:month").map(Value::is_truthy), Some(false));
    assert_eq!(extra_domain(&result[2]), vec![v!(["date", "=", false])]);
}

#[tokio::test]
async fn test_format_date_quarter_and_week_labels() {
    let (env, class) = fixture();
    let recs = Records::new(env, class, ());
    // 'QQQ yyyy' renders like babel: "Q1 2023"
    let groups = vec![Value::Tuple(vec![date(2023, 1, 1), v!(1)])];
    let result =
        web_read_group_format_impl(&recs, &["date:quarter".to_string()], &["__count".to_string()], &groups)
            .await
            .unwrap();
    let formatted = result[0].get("date:quarter").expect("formatted value");
    assert_eq!(formatted.idx(1).and_then(Value::as_str), Some("Q1 2023"));

    // weeks use `date_utils.weeknumber` (ISO here: the fixture language has
    // week_start = '1' = Monday): 2023-01-02 is W1 2023
    let groups = vec![Value::Tuple(vec![date(2023, 1, 2), v!(1)])];
    let result =
        web_read_group_format_impl(&recs, &["date:week".to_string()], &["__count".to_string()], &groups)
            .await
            .unwrap();
    let formatted = result[0].get("date:week").expect("formatted value");
    assert_eq!(formatted.idx(1).and_then(Value::as_str), Some("W1 2023"));
    assert_eq!(formatted.idx(0).and_then(Value::as_str), Some("2023-01-02"));
    // a week is 7 days long
    assert_eq!(extra_domain(&result[0]), vec![
        v!("&"),
        v!(["date", ">=", "2023-01-02"]),
        v!(["date", "<", "2023-01-09"]),
    ]);
}

#[tokio::test]
async fn test_format_datetime_hour_groupby() {
    let (env, class) = fixture();
    let recs = Records::new(env, class, ());
    let value = NaiveDate::from_ymd_opt(2023, 1, 5).unwrap().and_hms_opt(14, 0, 0).unwrap();
    let groups = vec![Value::Tuple(vec![Value::Datetime(value), v!(1)])];
    let result =
        web_read_group_format_impl(&recs, &["datetime:hour".to_string()], &["__count".to_string()], &groups)
            .await
            .unwrap();
    // 'HH:00 dd MMM' without a context timezone (the value stays naive UTC)
    let formatted = result[0].get("datetime:hour").expect("formatted value");
    assert_eq!(formatted.idx(0).and_then(Value::as_str), Some("2023-01-05 14:00:00"));
    assert_eq!(formatted.idx(1).and_then(Value::as_str), Some("14:00 05 Jan"));
    assert_eq!(extra_domain(&result[0]), vec![
        v!("&"),
        v!(["datetime", ">=", "2023-01-05 14:00:00"]),
        v!(["datetime", "<", "2023-01-05 15:00:00"]),
    ]);
}

#[tokio::test]
async fn test_format_date_number_granularity() {
    let (env, class) = fixture();
    let recs = Records::new(env, class, ());
    let groups = vec![Value::Tuple(vec![v!(7), v!(1)])];
    let result = web_read_group_format_impl(
        &recs,
        &["date:month_number".to_string()],
        &["__count".to_string()],
        &groups,
    )
    .await
    .unwrap();
    // the value stays the date-part number; the domain is the property path
    assert_eq!(result[0].get("date:month_number").and_then(Value::as_i64), Some(7));
    assert_eq!(extra_domain(&result[0]), vec![v!(["date.month", "=", 7])]);
}

#[tokio::test]
async fn test_format_groupby_on_dotted_many2one_path() {
    let (env, class) = fixture();
    let recs = Records::new(env, class, ());
    let groups = vec![Value::Tuple(vec![v!("Company A"), v!(1)])];
    // `company_id.display_name` exercises the sub-formatter path; the raw
    // group value of a dotted groupby is the comodel's display_name value
    let result = web_read_group_format_impl(
        &recs,
        &["company_id.display_name".to_string()],
        &["__count".to_string()],
        &groups,
    )
    .await
    .unwrap();
    // the value follows the sub-formatter (display_name char -> identity)
    assert_eq!(
        result[0].get("company_id.display_name").and_then(Value::as_str),
        Some("Company A")
    );
    // Domain(company_id, 'any', Domain(display_name, '=', 'Company A'))
    assert_eq!(
        extra_domain(&result[0]),
        vec![v!(["company_id", "any", v!([v!(["display_name", "=", "Company A"])])])]
    );
}

#[tokio::test]
async fn test_format_id_groupby() {
    let (env, class) = fixture();
    let recs = Records::new(env.clone(), class, ());
    let record = recs.browse(3);
    test_util::seed_cache_value(&record, "display_name", v!("Third")).await;

    let groups = vec![Value::Tuple(vec![v!(3), v!(1)])];
    let result = web_read_group_format_impl(&recs, &["id".to_string()], &["__count".to_string()], &groups)
        .await
        .unwrap();
    // field_name == 'id' takes the many2one formatter on the model itself
    let formatted = result[0].get("id").expect("formatted value");
    assert_eq!(formatted.idx(0).and_then(Value::as_i64), Some(3));
    assert_eq!(formatted.idx(1).and_then(Value::as_str), Some("Third"));
    assert_eq!(extra_domain(&result[0]), vec![v!(["id", "=", 3])]);
}

#[tokio::test]
async fn test_groupby_formatter_invalid_granularity() {
    let (env, class) = fixture();
    let recs = Records::new(env, class, ());
    let err = match groupby_formatter(&recs, "date:century", &[]).await {
        Ok(_) => panic!("expected an error for date:century"),
        Err(err) => err,
    };
    assert!(err.to_string().contains("isn't a valid granularity"), "{err}");
    // a date groupby without granularity is an assertion error in Python
    let err = match groupby_formatter(&recs, "date", &[]).await {
        Ok(_) => panic!("expected an error for date"),
        Err(err) => err,
    };
    assert!(err.to_string().contains("Granularity is missing"), "{err}");
}
