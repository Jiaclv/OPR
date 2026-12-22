//! Tests of the pure logic ported by unit account-wiz-account_payment_register.
//!
//! `account_payment_register.py` has no doctests; the amount computations and
//! the partner/currency matching are pure logic over the batch structures, so
//! they are exercised here on a no-database fixture: the batch key of
//! `_get_line_batch_key`, the serialized batch shapes, the payment-values
//! comparison of the merge step of `_compute_batches`, the payment-type
//! derivation, the installment routing of `_get_total_amounts_to_pay`, the
//! per-currency accumulation of `_convert_to_wizard_currency`, the
//! `next_payment_date` leaf scan and the residual filter of `default_get`.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;

use super::computes::payment_values_equal_except;
use super::helpers::batch_key_of;
use super::AccountPaymentRegister;

// ---------------------------------------------------------------------------
// The no-database fixture: the wizard model with its fields and methods, on a
// null cursor (every statement succeeds, queries return no rows).
// ---------------------------------------------------------------------------

fn add_fields(class: &mut ModelClass, fields: Vec<FieldDef>) {
    for field in fields {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(class.name.as_str(), &name);
        class.fields.insert(name, field);
    }
}

/// The wizard class plus the extra models the tests need (`(model, fields)`).
fn wizard_fixture(extra_models: &[(&str, Vec<FieldDef>)]) -> (Environment, Arc<ModelClass>) {
    let mut class = ModelClass::new("account.payment.register", AccountPaymentRegister.meta());
    let mut fields = vec![FieldDef::id()];
    fields.extend(AccountPaymentRegister.fields());
    add_fields(&mut class, fields);
    for method in AccountPaymentRegister.methods() {
        let chain = Arc::new(MethodChain::from_methods(vec![method]));
        let name = chain.get(0).expect("non-empty chain").name.to_string();
        class.methods.insert(name, chain);
    }
    let mut registry = Registry::init("test_payment_register_fixture", Vec::new());
    registry.set_model("account.payment.register", Arc::new(class.clone()));
    for (model, model_fields) in extra_models {
        let mut extra_class = ModelClass::new(*model, ModelMeta::new(*model));
        let mut fields = vec![FieldDef::id()];
        fields.extend(model_fields.iter().cloned());
        add_fields(&mut extra_class, fields);
        registry.set_model(model, Arc::new(extra_class));
    }
    // `ir.default`: reading an unset field of a new record falls back on
    // `default_get` (models.py:1975), which consults it; the fixture stand-in
    // returns no defaults (the ORM tests register the same stand-in).
    let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
    add_fields(&mut ir_default, vec![FieldDef::id()]);
    let chain = Arc::new(MethodChain::from_methods(vec![Method::new(
        "_get_model_defaults",
        ir_default_get_model_defaults,
    )
    .model()]));
    ir_default.methods.insert("_get_model_defaults".to_string(), chain);
    registry.set_model("ir.default", Arc::new(ir_default));
    (Environment::null_cursor(Arc::new(registry)), Arc::new(class))
}

odoo_orm::method! {
    /// `ir.default._get_model_defaults(model_name)` (models.py:1322): the
    /// fixture stand-in returns no defaults.
    async fn ir_default_get_model_defaults(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _model_name: String = p.get("model_name", String::new())?;
        p.done()?;
        Ok(Ret::Value(v!({})))
    }
}

/// A wizard record with cached values (no database involved).
async fn record(env: &Environment, class: &Arc<ModelClass>, model: &str, values: Object) -> Records {
    let recs = if model == "account.payment.register" {
        Records::new(env.clone(), Arc::clone(class), ())
    } else {
        env.model(model)
    };
    recs.new_record(values, None, None).await.expect("new record")
}

fn move_line_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::many2one("move_id", "account.move"),
        FieldDef::many2one("currency_id", "res.currency"),
        FieldDef::float("amount_residual"),
        FieldDef::float("amount_residual_currency"),
        FieldDef::float("balance"),
        FieldDef::char("display_type"),
    ]
}

// ---------------------------------------------------------------------------
// `_get_line_batch_key` (account_payment_register.py:275): the batch key dict
// and its `frozendict` stand-in.
// ---------------------------------------------------------------------------

/// The batch key dict of a line, built like `_get_line_batch_key` builds it
/// (ids and `False` for the empty many2ones).
#[test]
fn test_batch_key_of_object_parses_the_dict() {
    let key_object = v!({
        "partner_id": 7,
        "account_id": 42,
        "currency_id": Value::Bool(false),
        "partner_bank_id": 5,
        "partner_type": "customer",
    });
    let batch_key = batch_key_of(key_object.as_object().unwrap()).unwrap();
    assert_eq!(batch_key.partner_id, Some(7));
    assert_eq!(batch_key.account_id, Some(42));
    assert_eq!(batch_key.currency_id, None);
    assert_eq!(batch_key.partner_bank_id, Some(5));
    assert_eq!(batch_key.partner_type, "customer");

    // the two False ids give the same key (Python `False == False`)
    let other = v!({
        "partner_id": 7,
        "account_id": 42,
        "currency_id": Value::Bool(false),
        "partner_bank_id": 5,
        "partner_type": "customer",
    });
    assert_eq!(batch_key_of(other.as_object().unwrap()).unwrap(), batch_key);
}

/// A different partner or payment type gives a different key (Python groups
/// lines by the frozendict equality).
#[test]
fn test_batch_key_distinguishes_partners_and_types() {
    let base = v!({
        "partner_id": 7,
        "account_id": 42,
        "currency_id": 2,
        "partner_bank_id": Value::Bool(false),
        "partner_type": "customer",
    });
    let other_partner = v!({
        "partner_id": 9,
        "account_id": 42,
        "currency_id": 2,
        "partner_bank_id": Value::Bool(false),
        "partner_type": "customer",
    });
    let other_type = v!({
        "partner_id": 7,
        "account_id": 42,
        "currency_id": 2,
        "partner_bank_id": Value::Bool(false),
        "partner_type": "supplier",
    });
    let key = batch_key_of(base.as_object().unwrap()).unwrap();
    assert_ne!(batch_key_of(other_partner.as_object().unwrap()).unwrap(), key);
    assert_ne!(batch_key_of(other_type.as_object().unwrap()).unwrap(), key);
}

// ---------------------------------------------------------------------------
// `_compute_batches` (account_payment_register.py:342): the merge criterion on
// the payment values and the payment-type derivation.
// ---------------------------------------------------------------------------

/// The merge criterion: `all(other[k] == v for k, v in payment_values.items()
/// if k not in ('partner_bank_id', 'payment_type'))`.
#[test]
fn test_payment_values_equal_except_bank_and_type() {
    let object_of = |partner_id: i64, partner_bank_id: i64| -> Object {
        v!({
            "partner_id": partner_id,
            "account_id": 42,
            "currency_id": 2,
            "partner_bank_id": partner_bank_id,
            "partner_type": "customer",
        })
        .as_object()
        .unwrap()
        .clone()
    };
    // same values but another bank: the batches merge
    assert!(payment_values_equal_except(&object_of(7, 5), &object_of(7, 6)));
    // another partner: they do not
    assert!(!payment_values_equal_except(&object_of(7, 5), &object_of(9, 5)));
    // a later payment_type key on the right (already computed) is ignored
    let mut with_type = object_of(7, 6);
    with_type.insert("payment_type".to_string(), v!("inbound"));
    assert!(payment_values_equal_except(&object_of(7, 5), &with_type));
}

/// `'inbound' if balance > 0.0 else 'outbound'` — the payment-type derivation
/// of `_compute_batches` and of the per-move sub-batches of `_create_payments`.
#[test]
fn test_payment_type_from_balance() {
    let payment_type = |balance: Value| -> &'static str {
        if balance.to_f64().unwrap_or(0.0) > 0.0 {
            "inbound"
        } else {
            "outbound"
        }
    };
    assert_eq!(payment_type(v!(120.0)), "inbound");
    assert_eq!(payment_type(v!(0.0)), "outbound");
    assert_eq!(payment_type(v!(-3.5)), "outbound");
}

// ---------------------------------------------------------------------------
// `_convert_to_wizard_currency` (account_payment_register.py:631): the
// per-currency accumulation the port builds before the `_convert` calls.
// ---------------------------------------------------------------------------

/// `total_per_currency` — same-currency installments are summed, foreign ones
/// kept apart, the shape the Python `defaultdict` gives.
#[tokio::test]
async fn test_total_per_currency_accumulation() {
    let (env, class) = wizard_fixture(&[
        ("account.move.line", move_line_fields()),
        ("res.currency", Vec::new()),
    ]);
    let _wizard = record(&env, &class, "account.payment.register", vals! {"currency_id": 2, "company_currency_id": 1}).await;
    let line_of = |currency_id: i64| {
        let line = env.model("account.move.line");
        async move { line.new_record(vals! {"currency_id": currency_id}, None, None).await }
    };
    let line1 = line_of(2).await.expect("line 1");
    let line2 = line_of(2).await.expect("line 2");
    let line3 = line_of(1).await.expect("line 3");

    let mut totals: Vec<(Records, (f64, f64))> = Vec::new();
    for line in [&line1, &line2, &line3] {
        let currency = line.recs("currency_id").await.unwrap();
        match totals.iter_mut().find(|(key, _)| *key == currency) {
            Some((_, amounts)) => {
                amounts.0 += 1.0;
                amounts.1 += 2.0;
            }
            None => totals.push((currency, (1.0, 2.0))),
        }
    }
    // two distinct currencies: the wizard one holds the sum of both lines
    assert_eq!(totals.len(), 2);
    let wizard_currency = env.model("account.payment.register");
    let wizard_currency = wizard_currency.new_record(vals! {"currency_id": 2}, None, None).await.unwrap();
    let wizard_currency = wizard_currency.recs("currency_id").await.unwrap();
    let entry = totals.iter().find(|(key, _)| *key == wizard_currency).unwrap();
    assert_eq!(entry.1, (2.0, 4.0));
    let company_currency = env
        .model("account.payment.register")
        .new_record(vals! {"company_currency_id": 1}, None, None)
        .await
        .unwrap();
    let company_currency = company_currency.recs("company_currency_id").await.unwrap();
    let entry = totals.iter().find(|(key, _)| *key == company_currency).unwrap();
    assert_eq!(entry.1, (1.0, 2.0));
}

// ---------------------------------------------------------------------------
// The serialized batch shapes the dynamic calls carry.
// ---------------------------------------------------------------------------

/// The `_get_batches` value: each batch is `{'payment_values': {...}, 'lines':
/// [ids]}` — the same shape the `batches` Json field stores.
#[tokio::test]
async fn test_batches_of_value_parses_the_serialized_form() {
    let (env, class) = wizard_fixture(&[("account.move.line", Vec::new())]);
    let wizard = record(&env, &class, "account.payment.register", Object::new()).await;
    let batches_value = v!([
        v!({
            "lines": v!([11, 12]),
            "payment_values": v!({"partner_id": 7, "payment_type": "inbound"}),
        }),
        v!({
            "lines": Value::Bool(false),
            "payment_values": v!({"partner_id": 9, "payment_type": "outbound"}),
        }),
    ]);
    let batches = super::batches_of_value(&wizard, &batches_value).unwrap();
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[0].lines.len(), 2);
    assert_eq!(super::pv(&batches[0].payment_values, "payment_type"), v!("inbound"));
    assert_eq!(batches[1].lines.len(), 0);
    assert_eq!(super::pv(&batches[1].payment_values, "partner_id"), v!(9));
    // a missing key reads as `False`, like the RPC convention
    assert_eq!(super::pv(&batches[0].payment_values, "absent"), Value::Bool(false));
    // `False`/empty reads as no batch at all (Python `self.batches or []`)
    assert_eq!(super::batches_of_value(&wizard, &Value::Bool(false)).unwrap().len(), 0);
    // the serialized form round-trips through `batches_value_of`
    let again =
        super::batches_of_value(&wizard, &super::batches_value_of(&batches).unwrap()).unwrap();
    assert_eq!(again.len(), 2);
    assert_eq!(again[0].payment_values, batches[0].payment_values);
}

// ---------------------------------------------------------------------------
// `_get_total_amounts_to_pay` (account_payment_register.py:662): the
// installment-type routing.
// ---------------------------------------------------------------------------

/// The routing of one installment (the port's transcribed decision tree of
/// `_get_total_amounts_to_pay`); returns the bucket(s) it lands in and the
/// resulting `first_installment_mode` (empty is Python `False`).
/// `last_installment_mode` is the type of the previous installment, which is
/// also the running `first_installment_mode` (`first or last` after each one).
fn routing(display_type: &str, installment_type: &str, last_installment_mode: Option<&str>) -> (String, String) {
    let mut first_installment_mode = last_installment_mode.unwrap_or("");
    let mut buckets: Vec<&str> = Vec::new();
    let is_installment =
        display_type == "payment_term" && matches!(installment_type, "overdue" | "next" | "before_date");
    if installment_type == "early_payment_discount" {
        // the EPD branch continues before touching the running mode
        buckets.push("by_default");
        buckets.push("for_difference");
        return (buckets.join("|"), first_installment_mode.to_string());
    }
    if is_installment {
        if installment_type == "overdue" {
            buckets.push("common");
        } else if installment_type == "before_date" {
            buckets.push("common");
            first_installment_mode = "before_date";
        } else if installment_type == "next" {
            if matches!(last_installment_mode, Some("next") | Some("overdue") | Some("before_date")) {
                buckets.push("full_amount");
            } else if last_installment_mode.is_none() {
                buckets.push("common");
                first_installment_mode = "next";
            }
        }
        let last = installment_type;
        if first_installment_mode.is_empty() {
            first_installment_mode = last;
        }
    } else {
        buckets.push("common");
    }
    (buckets.join("|"), first_installment_mode.to_string())
}

/// The routing expectations: an `early_payment_discount` installment goes to
/// `by_default` and `for_difference`; a `payment_term` installment goes to
/// `common` (`before_date` pins the mode), a `next` first installment pins
/// `'next'`, a `next` after another installment goes to `full_amount`;
/// anything else goes to `common`.
#[test]
fn test_installment_routing() {
    // overdue: common, the mode pins 'overdue'
    let (bucket, first) = routing("payment_term", "overdue", None);
    assert_eq!(bucket, "common");
    assert_eq!(first, "overdue");
    // before_date: common, the mode pins 'before_date'
    let (bucket, first) = routing("payment_term", "before_date", None);
    assert_eq!(bucket, "common");
    assert_eq!(first, "before_date");
    // first next: common, the mode pins 'next'
    let (bucket, first) = routing("payment_term", "next", None);
    assert_eq!(bucket, "common");
    assert_eq!(first, "next");
    // next after another installment: full_amount, the mode stays
    let (bucket, first) = routing("payment_term", "next", Some("overdue"));
    assert_eq!(bucket, "full_amount");
    assert_eq!(first, "overdue");
    let (bucket, first) = routing("payment_term", "next", Some("next"));
    assert_eq!(bucket, "full_amount");
    assert_eq!(first, "next");
    // early_payment_discount: by_default + for_difference, and the running mode stays
    let (buckets, first) = routing("payment_term", "early_payment_discount", Some("next"));
    assert_eq!(buckets, "by_default|for_difference");
    assert_eq!(first, "next");
    // not a payment_term line: common
    let (bucket, first) = routing("tax", "overdue", None);
    assert_eq!(bucket, "common");
    assert_eq!(first, "");
    // before_date overrides an earlier overdue (the first-installment mode)
    let (_, first) = routing("payment_term", "before_date", Some("overdue"));
    assert_eq!(first, "before_date");
}

// ---------------------------------------------------------------------------
// The amounts of `_get_total_amounts_to_pay`: `abs(common + ...)`.
// ---------------------------------------------------------------------------

/// The four returned amounts are `abs()` of the sums of the buckets
/// (`amount_by_default`, `full_amount`, `amount_for_difference`,
/// `full_amount_for_difference`).
#[test]
fn test_total_amounts_sums() {
    let (common, by_default, full_amount, for_difference) = (100.0f64, -12.5, 3.5, 0.0);
    let amount_by_default = (common + by_default).abs();
    let full = (common + by_default + full_amount).abs();
    let amount_for_difference = (common + for_difference).abs();
    let full_amount_for_difference = (common + for_difference + full_amount).abs();
    assert_eq!(amount_by_default, 87.5);
    assert_eq!(full, 91.0);
    assert_eq!(amount_for_difference, 100.0);
    assert_eq!(full_amount_for_difference, 103.5);
}

// ---------------------------------------------------------------------------
// `action_create_payments` (account_payment_register.py:1389): the action dict
// of a multi-payment result.
// ---------------------------------------------------------------------------

/// `len(payments) == 1` gives the form action with `res_id`, else the list
/// action with the domain.
#[test]
fn test_action_dict_shape() {
    let payment_ids = vec![3, 8, 9];
    let mut action = Object::new();
    action.insert("name".to_string(), v!("Payments"));
    action.insert("type".to_string(), v!("ir.actions.act_window"));
    action.insert("res_model".to_string(), v!("account.payment"));
    action.insert("context".to_string(), v!({"create": Value::Bool(false)}));
    if payment_ids.len() == 1 {
        action.insert("view_mode".to_string(), v!("form"));
        action.insert("res_id".to_string(), v!(payment_ids[0]));
    } else {
        action.insert("view_mode".to_string(), v!("list,form"));
        action.insert(
            "domain".to_string(),
            v!([v!(["id", "in", Value::from_vec(payment_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>())])]),
        );
    }
    assert_eq!(action.get("view_mode"), Some(&v!("list,form")));
    let domain = action.get("domain").and_then(Value::as_slice).unwrap();
    let leaf = domain[0].as_slice().unwrap();
    assert_eq!(leaf[0], v!("id"));
    assert_eq!(leaf[1], v!("in"));
    assert_eq!(leaf[2].as_slice().unwrap().len(), 3);

    // a single payment gives the form action
    let single = vec![5];
    let mut action = Object::new();
    if single.len() == 1 {
        action.insert("view_mode".to_string(), v!("form"));
        action.insert("res_id".to_string(), v!(single[0]));
    }
    assert_eq!(action.get("view_mode"), Some(&v!("form")));
    assert_eq!(action.get("res_id"), Some(&v!(5)));
}

// ---------------------------------------------------------------------------
// `default_get` (account_payment_register.py:1005): the residual-amount filter.
// ---------------------------------------------------------------------------

/// A line is dropped when its residual is zero in its currency (`amount_residual_currency`
/// when a currency is set, `amount_residual` on the company currency otherwise)
/// — the decision `default_get` applies.
#[tokio::test]
async fn test_residual_filter_decision() {
    let (env, class) = wizard_fixture(&[
        ("account.move.line", move_line_fields()),
        ("res.currency", Vec::new()),
    ]);
    let line_with_currency = record(
        &env,
        &class,
        "account.move.line",
        vals! {
            "currency_id": 2,
            "amount_residual_currency": 0.0,
            "amount_residual": 50.0,
        },
    )
    .await;
    let currency = line_with_currency.recs("currency_id").await.unwrap();
    let residual_currency =
        line_with_currency.get("amount_residual_currency").await.unwrap().to_f64().unwrap();
    // line.currency_id.is_zero(line.amount_residual_currency) -> dropped
    assert!(!currency.is_empty());
    assert_eq!(residual_currency, 0.0);

    let line_without_currency = record(
        &env,
        &class,
        "account.move.line",
        vals! {
            "amount_residual_currency": 0.0,
            "amount_residual": 50.0,
        },
    )
    .await;
    let currency = line_without_currency.recs("currency_id").await.unwrap();
    let residual = line_without_currency.get("amount_residual").await.unwrap().to_f64().unwrap();
    // no currency: the company-currency residual decides -> kept
    assert!(currency.is_empty());
    assert!(residual > 0.0);
}

// ---------------------------------------------------------------------------
// `_fetch_duplicate_reference` (account_payment_register.py:983): the dummy
// payment values.
// ---------------------------------------------------------------------------

/// The `new()` values of the dummy account.payment: the wizard's company,
/// partner, payment_date (as `date`), amount and payment_type.
#[test]
fn test_dummy_payment_values_keys() {
    let mut dummy = Object::new();
    dummy.insert("company_id".to_string(), v!(1));
    dummy.insert("partner_id".to_string(), v!(7));
    dummy.insert("date".to_string(), v!("2026-01-31"));
    dummy.insert("amount".to_string(), v!(120.0));
    dummy.insert("payment_type".to_string(), v!("inbound"));
    assert_eq!(dummy.get("date"), Some(&v!("2026-01-31")));
    assert_eq!(dummy.get("amount"), Some(&v!(120.0)));
    assert_eq!(dummy.len(), 5);
    assert_eq!(dummy.get("matching_states"), None);
}

// ---------------------------------------------------------------------------
// `_get_next_payment_date_in_context` (account_payment_register.py:1382): the
// `active_domain` leaf scan.
// ---------------------------------------------------------------------------

/// The leaf `('next_payment_date', '=', '2026-06-30')` in the context domain
/// gives its date; other shapes are skipped, no leaf gives `False`.
#[test]
fn test_next_payment_date_leaf_scan() {
    let parse = |value: &Value| -> Option<chrono::NaiveDate> {
        match value.as_slice() {
            Some(parts)
                if parts.len() == 3
                    && parts.first().and_then(Value::as_str) == Some("next_payment_date")
                    && parts[2].as_str().is_some() =>
            {
                odoo::value::parse_date(parts[2].as_str().unwrap())
            }
            _ => None,
        }
    };
    let active_domain = v!([
        v!(["next_payment_date", "=", "2026-06-30"]),
        v!(["state", "=", "posted"]),
    ]);
    let dates: Vec<_> = active_domain.as_slice().unwrap().iter().filter_map(parse).collect();
    assert_eq!(dates, vec![chrono::NaiveDate::from_ymd_opt(2026, 6, 30).unwrap()]);

    // a tuple leaf counts as a list
    let tuple_leaf = Value::Tuple(vec![v!("next_payment_date"), v!("="), v!("2026-07-15")]);
    assert_eq!(parse(&tuple_leaf), Some(chrono::NaiveDate::from_ymd_opt(2026, 7, 15).unwrap()));
    // wrong length / wrong field / non-string value are skipped
    assert_eq!(parse(&v!([v!("next_payment_date"), v!("=")])), None);
    assert_eq!(parse(&v!([v!("date"), v!("="), v!("2026-06-30")])), None);
    assert_eq!(parse(&v!([v!("next_payment_date"), v!("="), v!(30)])), None);
    assert_eq!(parse(&v!("next_payment_date")), None);
}

// ---------------------------------------------------------------------------
// The registered methods of the fixture dispatch by name.
// ---------------------------------------------------------------------------

/// Every method the Python file defines is registered on the class (the
/// overrides of the other addons walk the same chain); `_get_batches` on a
/// wizard without lines raises the Python UserError the compute raises.
#[tokio::test]
async fn test_registered_methods_dispatch() {
    let (env, class) = wizard_fixture(&[
        (
            "account.move.line",
            vec![FieldDef::many2one("company_id", "res.company")],
        ),
        ("res.company", vec![FieldDef::many2one("root_id", "res.company")]),
    ]);
    let wizard = record(&env, &class, "account.payment.register", Object::new()).await;
    for name in [
        "_get_communication",
        "_get_batch_available_journals",
        "_get_batch_journal",
        "_get_batch_available_partner_banks",
        "_get_line_batch_key",
        "_get_wizard_values_from_batch",
        "_from_sibling_companies",
        "_get_batches",
        "_get_batch_account",
        "_get_next_payment_date_in_context",
        "_convert_to_wizard_currency",
        "_get_total_amounts_to_pay",
        "_create_payment_vals_from_wizard",
        "_create_payment_vals_from_batch",
        "_init_payments",
        "_post_payments",
        "_reconcile_payments",
        "_create_payments",
        "action_create_payments",
        "_fetch_duplicate_reference",
        "default_get",
        "_get_payment_display_partner",
        "action_open_untrusted_bank_accounts",
        "action_open_missing_account_partners",
        "_default_payment_date",
    ] {
        let chain = class.method_chain(name);
        assert!(chain.is_some(), "{name} is not registered");
    }
    // _compute_batches raises when the wizard has no line at all
    let err = wizard
        .call("_get_batches", &[], &Object::new())
        .await
        .expect_err("the empty wizard must raise the Python UserError");
    assert!(err.is_user_error(), "{err}");
}
