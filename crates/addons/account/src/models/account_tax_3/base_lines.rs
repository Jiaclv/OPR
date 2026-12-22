//! The base-line preparation methods of `account.tax`
//! (`odoo/addons/account/models/account_tax.py` lines 1551-1745):
//! `_turn_base_lines_is_refund_flag_off`, `_get_base_line_field_value_from_record`,
//! `_prepare_base_line_for_taxes_computation` and
//! `_prepare_tax_line_for_taxes_computation`.
//!
//! The `record` argument of the preparation methods travels through the
//! dynamic calls as a `Value`: a dict (`Value::Object` — the mirror of the
//! same methods in account_tax.js), ids (`Int`, a list of ids or the
//! `__new_id__` object — a recordset), or a falsy value. A recordset record is
//! browsed on `account.move.line` — every in-tree caller of
//! `_prepare_base_line_for_taxes_computation` passes an account.move.line;
//! foreign-model recordsets (e.g. sale.order.line) have no in-tree ported
//! caller and would read the wrong fields (see the status file).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{call_value, ids_of_value};

// ---------------------------------------------------------------------------
// `_turn_base_lines_is_refund_flag_off` (account_tax.py:1552)
// ---------------------------------------------------------------------------

method! {
    /// `_turn_base_lines_is_refund_flag_off(self, base_lines)` — `@api.model`
    /// (account_tax.py:1552): reverse the sign of the quantity plus all data
    /// in tax details, for each of the base lines.
    ///
    /// The per-line work is `_turn_base_line_is_refund_flag_off`
    /// (account_tax.py:1512, unit account-mdl-account_tax_2); the port calls
    /// it through the dynamic dispatch.
    pub async fn _turn_base_lines_is_refund_flag_off(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = p.get("base_lines", Value::Bool(false))?;
        p.done()?;
        let lines = base_lines
            .as_slice()
            .map(|items| items.to_vec())
            .unwrap_or_default();
        let mut new_base_lines = Vec::with_capacity(lines.len());
        for base_line in lines {
            let ret = recs
                .call("_turn_base_line_is_refund_flag_off", &[base_line], &Object::new())
                .await?;
            new_base_lines.push(call_value(ret));
        }
        Ok(Ret::Value(Value::from_vec(new_base_lines)))
    }
}

// ---------------------------------------------------------------------------
// `_get_base_line_field_value_from_record` (account_tax.py:1563)
// ---------------------------------------------------------------------------

/// The `fallback` argument of the internal `load` helper: a plain Python value
/// (`None`, `0`, `0.0`, `{}`...) or an empty recordset of a model
/// (`self.env['product.product']`). Python computes
/// `need_origin = isinstance(fallback, models.Model)`; the port flags it here.
pub(super) enum Fallback<'a> {
    /// A plain value: no `_origin` applied to the result.
    Value(&'a Value),
    /// An empty recordset of the named model: the result gets `_origin`
    /// applied (a record under construction is replaced by the record it
    /// originates from). The value of the fallback is the falsy `False`, the
    /// port's representation of an empty recordset; the model name only
    /// documents the Python call site.
    Recordset(#[allow(dead_code)] &'a str),
}

impl Fallback<'_> {
    fn value(&self) -> Value {
        match self {
            Fallback::Value(value) => (*value).clone(),
            // `self.env['model']` as a `Value`: the falsy empty recordset
            Fallback::Recordset(_) => Value::Bool(false),
        }
    }
}

/// Whether the `record` value stands for a recordset: ids, a list of ids or
/// the `__new_id__` object (a `Value::Object` that is not a dict record).
fn is_recordset_value(value: &Value) -> bool {
    match value {
        Value::Int(_) => true,
        Value::Object(_) => odoo_orm::identifiers::NewId::from_value(value).is_some(),
        Value::Array(_) | Value::Tuple(_) => !super::ids_of_value(value).is_empty(),
        _ => false,
    }
}

/// `value._origin`: a record under construction becomes the record it
/// originates from; saved records and falsy values stay.
fn origin_of(value: Value) -> Value {
    match &value {
        Value::Object(_) => match odoo_orm::identifiers::NewId::from_value(&value) {
            Some(new_id) => match new_id.origin() {
                Some(origin) => Value::Int(origin),
                // a NewId without origin has an empty `_origin`
                None => Value::Bool(false),
            },
            None => value,
        },
        Value::Array(items) => {
            // a multi recordset keeps its saved ids and replaces the new ones
            // by their origins (Python browses the origin ids)
            let mut ids = Vec::with_capacity(items.len());
            for item in items {
                match odoo_orm::identifiers::NewId::from_value(item) {
                    Some(new_id) => {
                        if let Some(origin) = new_id.origin() {
                            ids.push(Value::Int(origin));
                        }
                    }
                    None => ids.push(item.clone()),
                }
            }
            Value::from_vec(ids)
        }
        _ => value,
    }
}

/// The model the recordset `record` values are browsed on. Every in-tree
/// caller passes an `account.move.line`.
pub(super) const RECORD_MODEL: &str = "account.move.line";

/// The body of `_get_base_line_field_value_from_record`: extract a default
/// value for a record or something looking like a record.
///
/// Suppose field is 'product_id' and fallback is `self.env['product.product']`:
/// if record is an account.move.line, the returned product_id is
/// `record.product_id._origin`; if record is a dict, it is
/// `record.get('product_id', fallback)`.
pub(super) async fn get_base_line_field_value_from_record(
    recs: &Records,
    record: &Value,
    field: &str,
    extra_values: &Object,
    fallback: Fallback<'_>,
    from_base_line: bool,
) -> OdooResult<Value> {
    let need_origin = matches!(fallback, Fallback::Recordset(_));
    let fallback = fallback.value();
    let value = if extra_values.contains_key(field) {
        // `value = extra_values[field] or fallback`
        let extra = &extra_values[field];
        if extra.is_truthy() {
            extra.clone()
        } else {
            fallback
        }
    } else if is_recordset_value(record) && !from_base_line {
        // `isinstance(record, models.Model) and field in record._fields`:
        // the port browses the ids on RECORD_MODEL (see the module docs);
        // `record[field]` on a recordset without the field is the fallback
        let line = recs.model(RECORD_MODEL).browse(ids_of_value(record));
        let has_field = recs
            .env()
            .registry()
            .get(RECORD_MODEL)
            .map(|class| class.field(field).is_some())
            .unwrap_or(false);
        if has_field {
            line.get(field).await?
        } else {
            fallback
        }
    } else if let Some(dict) = record.as_object() {
        // `isinstance(record, dict)`: `record.get(field, fallback)`
        dict.get(field).cloned().unwrap_or(fallback)
    } else {
        fallback
    };
    if need_origin {
        Ok(origin_of(value))
    } else {
        Ok(value)
    }
}

method! {
    /// `_get_base_line_field_value_from_record(self, record, field,
    /// extra_values, fallback, from_base_line=False)` — `@api.model`
    /// (account_tax.py:1563). Mirror of the same method in account_tax.js.
    ///
    /// The `fallback` travels through the dynamic call as a plain value: the
    /// recordset fallbacks (`self.env['product.product']`, ...) are internal
    /// (see [`Fallback`]), so this registered form never applies `_origin` —
    /// like Python for a `None` or scalar fallback.
    pub async fn _get_base_line_field_value_from_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record: Value = p.get("record", Value::Null)?;
        let field: String = p.get("field", String::new())?;
        let extra_values: Value = p.get("extra_values", v!({}))?;
        let fallback: Value = p.get("fallback", Value::Null)?;
        let from_base_line: bool = p.get("from_base_line", false)?;
        p.done()?;
        let extra_values = extra_values.as_object().cloned().unwrap_or_default();
        let value = get_base_line_field_value_from_record(
            recs,
            &record,
            &field,
            &extra_values,
            Fallback::Value(&fallback),
            from_base_line,
        )
        .await?;
        Ok(Ret::Value(value))
    }
}

// ---------------------------------------------------------------------------
// `_prepare_base_line_for_taxes_computation` (account_tax.py:1596)
// ---------------------------------------------------------------------------

/// The body of `_prepare_base_line_for_taxes_computation`: convert any
/// representation of a business object ('record') into a base line, a dict
/// used by the generic helpers of the taxes computation.
pub(super) async fn prepare_base_line_for_taxes_computation(
    recs: &Records,
    record: &Value,
    kwargs: &Object,
) -> OdooResult<Object> {
    // `def load(field, fallback): return
    //  self._get_base_line_field_value_from_record(record, field, kwargs, fallback)`
    macro_rules! load {
        ($field:expr, $fallback:expr) => {
            get_base_line_field_value_from_record(recs, record, $field, kwargs, $fallback, false)
                .await?
        };
    }

    // `currency = (load('currency_id', None) or load('company_currency_id', None)
    //              or load('company_id', self.env['res.company']).currency_id
    //              or self.env['res.currency'])`
    let mut currency = load!("currency_id", Fallback::Value(&null));
    if !currency.is_truthy() {
        currency = load!("company_currency_id", Fallback::Value(&null));
    }
    if !currency.is_truthy() {
        // `load('company_id', self.env['res.company']).currency_id`
        let company = load!("company_id", Fallback::Recordset("res.company"));
        if company.is_truthy() {
            let company_currency = recs
                .model("res.company")
                .browse(ids_of_value(&company))
                .recs("currency_id")
                .await?;
            currency = super::ids_value(&company_currency);
        }
    }
    if !currency.is_truthy() {
        // `or self.env['res.currency']`
        currency = Value::Bool(false);
    }

    let mut base_line = Object::new();
    // `base_line = {**kwargs, 'record': record, ...}` — the explicit keys
    // below override the kwargs
    for (key, value) in kwargs {
        base_line.insert(key.clone(), value.clone());
    }
    base_line.insert("record".to_string(), record.clone());
    base_line.insert("id".to_string(), load!("id", Fallback::Value(&Value::Int(0))));

    // Basic fields:
    base_line.insert("product_id".to_string(), load!("product_id", Fallback::Recordset("product.product")));
    base_line.insert("product_uom_id".to_string(), load!("product_uom_id", Fallback::Recordset("uom.uom")));
    base_line.insert("tax_ids".to_string(), load!("tax_ids", Fallback::Recordset("account.tax")));
    base_line.insert("price_unit".to_string(), load!("price_unit", Fallback::Value(&Value::from(0.0))));
    base_line.insert("quantity".to_string(), load!("quantity", Fallback::Value(&Value::from(0.0))));
    base_line.insert("discount".to_string(), load!("discount", Fallback::Value(&Value::from(0.0))));
    base_line.insert("currency_id".to_string(), currency);

    // The special_mode for the taxes computation:
    // - False for the normal behavior.
    // - total_included to force all taxes to be price included.
    // - total_excluded to force all taxes to be price excluded.
    let special_mode = kwargs.get("special_mode").cloned().unwrap_or(Value::Bool(false));
    base_line.insert(
        "special_mode".to_string(),
        if special_mode.is_truthy() {
            special_mode
        } else {
            Value::Bool(false)
        },
    );

    // The document_tax_mode for the taxes computation:
    // - False for non-document cases.
    // - tax_included to get price_unit including all taxes.
    // - tax_excluded to get price_unit excluding all taxes.
    base_line.insert("document_tax_mode".to_string(), load!("document_tax_mode", Fallback::Value(&Value::Bool(false))));

    // A special typing of base line for some custom behavior:
    // - False for the normal behavior.
    // - early_payment if the base line represent an early payment in mixed mode.
    // - cash_rounding if the base line is a delta to round the business object for the cash rounding feature.
    // - non_deductible if the base line is used to compute non deductible amounts in bills.
    let special_type = kwargs.get("special_type").cloned().unwrap_or(Value::Bool(false));
    base_line.insert(
        "special_type".to_string(),
        if special_type.is_truthy() {
            special_type
        } else {
            Value::Bool(false)
        },
    );

    // All computation are managing the foreign currency and the local one.
    // This is the rate to be applied when generating the tax details (see '_add_tax_details_in_base_line').
    base_line.insert("rate".to_string(), load!("rate", Fallback::Value(&Value::from(1.0))));

    // Add a function allowing to filter out some taxes during the evaluation. Those taxes can't be removed from the base_line
    // when dealing with group of taxes to maintain a correct link between the child tax and its parent.
    let filter_tax_function = kwargs.get("filter_tax_function").cloned().unwrap_or(Value::Bool(false));
    base_line.insert(
        "filter_tax_function".to_string(),
        if filter_tax_function.is_truthy() {
            filter_tax_function
        } else {
            null
        },
    );

    // ===== Accounting stuff =====

    // The sign of the business object regarding its accounting balance.
    base_line.insert("sign".to_string(), load!("sign", Fallback::Value(&Value::from(1.0))));

    // If the document is a refund or not to know which repartition lines must be used.
    base_line.insert("is_refund".to_string(), load!("is_refund", Fallback::Value(&Value::Bool(false))));

    // Extra fields for tax lines generation:
    base_line.insert("partner_id".to_string(), load!("partner_id", Fallback::Recordset("res.partner")));
    base_line.insert("account_id".to_string(), load!("account_id", Fallback::Recordset("account.account")));
    base_line.insert("analytic_distribution".to_string(), load!("analytic_distribution", Fallback::Value(&null)));

    // `extra_tax_data = self._import_base_line_extra_tax_data(base_line,
    //  load('extra_tax_data', {}) or {})` — the import belongs to unit
    // account-mdl-account_tax_2 (account_tax.py:1434); the dynamic dispatch.
    let extra_tax_data_value = load!("extra_tax_data", Fallback::Value(&Value::Object(Object::new())));
    let extra_tax_data = if extra_tax_data_value.is_truthy() {
        extra_tax_data_value
    } else {
        Value::Object(Object::new())
    };
    let extra_tax_data = call_value(
        recs
            .call(
                "_import_base_line_extra_tax_data",
                &[Value::Object(base_line.clone()), extra_tax_data],
                &Object::new(),
            )
            .await?,
    );
    let extra_tax_data = extra_tax_data.as_object().cloned().unwrap_or_default();

    // `base_line.update({...})`
    let computation_key = match kwargs.get("computation_key") {
        Some(value) if value.is_truthy() => value.clone(),
        _ => extra_tax_data.get("computation_key").cloned().unwrap_or(Value::Bool(false)),
    };
    base_line.insert("computation_key".to_string(), computation_key);
    // For all computation that are inferring a base amount in order to reach a total you know in advance, you have to force some
    // base/tax amounts for the computation (E.g. down payment, combo products, global discounts etc).
    for field in ["manual_total_excluded_currency", "manual_total_excluded", "manual_tax_amounts"] {
        let value = match kwargs.get(field) {
            Some(value) if value.is_truthy() => value.clone(),
            _ => extra_tax_data.get(field).cloned().unwrap_or(Value::Bool(false)),
        };
        base_line.insert(field.to_string(), value);
    }
    if let Some(price_unit) = extra_tax_data.get("price_unit") {
        base_line.insert("price_unit".to_string(), price_unit.clone());
    }

    // Propagate custom values.
    if record.is_truthy() {
        if let Some(record_dict) = record.as_object() {
            for (key, value) in record_dict {
                if key.starts_with('_') && !base_line.contains_key(key) {
                    base_line.insert(key.clone(), value.clone());
                }
            }
        }
    }

    Ok(base_line)
}

method! {
    /// `_prepare_base_line_for_taxes_computation(self, record, **kwargs)` —
    /// `@api.model` (account_tax.py:1596). Mirror of the same method in
    /// account_tax.js. PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    pub async fn _prepare_base_line_for_taxes_computation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record: Value = p.get("record", Value::Null)?;
        let (_extra_args, extra_values) = p.remaining();
        let base_line = prepare_base_line_for_taxes_computation(recs, &record, &extra_values).await?;
        Ok(Ret::Value(Value::Object(base_line)))
    }
}

// ---------------------------------------------------------------------------
// `_prepare_tax_line_for_taxes_computation` (account_tax.py:1703)
// ---------------------------------------------------------------------------

/// The body of `_prepare_tax_line_for_taxes_computation`: convert any
/// representation of an accounting tax line ('record') into a python
/// dictionary used by `_prepare_tax_lines` to detect which tax line could be
/// updated, the ones to be created and the ones to be deleted.
pub(super) async fn prepare_tax_line_for_taxes_computation(
    recs: &Records,
    record: &Value,
    kwargs: &Object,
) -> OdooResult<Object> {
    macro_rules! load {
        ($field:expr, $fallback:expr) => {
            get_base_line_field_value_from_record(recs, record, $field, kwargs, $fallback, false)
                .await?
        };
    }

    let mut currency = load!("currency_id", Fallback::Value(&null));
    if !currency.is_truthy() {
        currency = load!("company_currency_id", Fallback::Value(&null));
    }
    if !currency.is_truthy() {
        // `load('company_id', self.env['res.company']).currency_id`
        let company = load!("company_id", Fallback::Recordset("res.company"));
        if company.is_truthy() {
            let company_currency = recs
                .model("res.company")
                .browse(ids_of_value(&company))
                .recs("currency_id")
                .await?;
            currency = super::ids_value(&company_currency);
        }
    }
    if !currency.is_truthy() {
        currency = Value::Bool(false);
    }

    // `return {**kwargs, ...}`
    let mut tax_line = Object::new();
    for (key, value) in kwargs {
        tax_line.insert(key.clone(), value.clone());
    }
    tax_line.insert("record".to_string(), record.clone());
    tax_line.insert("id".to_string(), load!("id", Fallback::Value(&Value::Int(0))));
    tax_line.insert(
        "tax_repartition_line_id".to_string(),
        load!("tax_repartition_line_id", Fallback::Recordset("account.tax.repartition.line")),
    );
    tax_line.insert("group_tax_id".to_string(), load!("group_tax_id", Fallback::Recordset("account.tax")));
    tax_line.insert("tax_ids".to_string(), load!("tax_ids", Fallback::Recordset("account.tax")));
    tax_line.insert("tax_tag_ids".to_string(), load!("tax_tag_ids", Fallback::Recordset("account.account.tag")));
    tax_line.insert("currency_id".to_string(), currency);
    tax_line.insert("partner_id".to_string(), load!("partner_id", Fallback::Recordset("res.partner")));
    tax_line.insert("account_id".to_string(), load!("account_id", Fallback::Recordset("account.account")));
    tax_line.insert("analytic_distribution".to_string(), load!("analytic_distribution", Fallback::Value(&null)));
    tax_line.insert("sign".to_string(), load!("sign", Fallback::Value(&Value::from(1.0))));
    tax_line.insert("amount_currency".to_string(), load!("amount_currency", Fallback::Value(&Value::from(0.0))));
    tax_line.insert("balance".to_string(), load!("balance", Fallback::Value(&Value::from(0.0))));
    Ok(tax_line)
}

method! {
    /// `_prepare_tax_line_for_taxes_computation(self, record, **kwargs)` —
    /// `@api.model` (account_tax.py:1703). [!] Only added python-side.
    pub async fn _prepare_tax_line_for_taxes_computation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record: Value = p.get("record", Value::Null)?;
        let (_extra_args, extra_values) = p.remaining();
        let tax_line = prepare_tax_line_for_taxes_computation(recs, &record, &extra_values).await?;
        Ok(Ret::Value(Value::Object(tax_line)))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::fixture_env;
    use odoo_orm::environments::Environment;

    use super::super::req_object;

    fn tax_recs(env: &Environment, class: &std::sync::Arc<ModelClass>) -> Records {
        Records::new(env.clone(), std::sync::Arc::clone(class), ())
    }

    async fn call_prepare(recs: &Records, record: Value, kwargs: Object) -> OdooResult<Object> {
        let ret = recs
            .call("_prepare_base_line_for_taxes_computation", &[record], &kwargs)
            .await?;
        match ret {
            odoo_orm::method::Ret::Value(Value::Object(object)) => Ok(object),
            _ => Err(OdooError::internal("_prepare_base_line... must return a dict")),
        }
    }

    #[tokio::test]
    async fn test_get_base_line_field_value_from_record_dict_and_extra_values() {
        let (env, class) = fixture_env();
        let recs = tax_recs(&env, &class);
        // a dict record: `record.get(field, fallback)`
        let record = v!({"product_id": 3, "quantity": 2.0});
        let extra_values = Object::new();
        let value = get_base_line_field_value_from_record(
            &recs,
            &record,
            "product_id",
            &extra_values,
            Fallback::Value(&Value::Int(0)),
            false,
        )
        .await
        .unwrap();
        assert_eq!(value, Value::Int(3));
        // extra_values win over the record, but a falsy extra gives the
        // fallback (`value = extra_values[field] or fallback`)
        let mut extra_values = Object::new();
        extra_values.insert("quantity".to_string(), Value::Bool(false));
        let value = get_base_line_field_value_from_record(
            &recs,
            &record,
            "quantity",
            &extra_values,
            Fallback::Value(&Value::from(7.0)),
            false,
        )
        .await
        .unwrap();
        assert_eq!(value, Value::from(7.0));
        // a field missing everywhere: the fallback
        let value = get_base_line_field_value_from_record(
            &recs,
            &record,
            "partner_id",
            &Object::new(),
            Fallback::Value(&Value::Int(9)),
            false,
        )
        .await
        .unwrap();
        assert_eq!(value, Value::Int(9));
        // a falsy record: the fallback
        let value = get_base_line_field_value_from_record(
            &recs,
            &Value::Bool(false),
            "product_id",
            &Object::new(),
            Fallback::Value(&Value::Int(9)),
            false,
        )
        .await
        .unwrap();
        assert_eq!(value, Value::Int(9));
    }

    #[tokio::test]
    async fn test_get_base_line_field_value_from_record_recordset() {
        let (env, class) = fixture_env();
        let recs = tax_recs(&env, &class);
        // a recordset record (ids): the field is read on account.move.line
        let record = Value::Int(1);
        let line = recs.model("account.move.line").browse(vec![Id::Db(1)]);
        line.set("product_id", Value::Int(3)).await.unwrap();
        let value = get_base_line_field_value_from_record(
            &recs,
            &record,
            "product_id",
            &Object::new(),
            Fallback::Recordset("product.product"),
            false,
        )
        .await
        .unwrap();
        assert_eq!(value, Value::Int(3));
        // a field the record has not: the fallback (Python falls through)
        let value = get_base_line_field_value_from_record(
            &recs,
            &record,
            "no_such_field",
            &Object::new(),
            Fallback::Recordset("product.product"),
            false,
        )
        .await
        .unwrap();
        assert_eq!(value, Value::Bool(false));
    }

    #[tokio::test]
    async fn test_prepare_base_line_dict_record_and_defaults() {
        let (env, class) = fixture_env();
        let recs = tax_recs(&env, &class);
        let record = v!({"product_id": 3, "quantity": 2.0, "_private": "kept"});
        let base_line = call_prepare(&recs, record, Object::new()).await.unwrap();
        // the explicit defaults
        assert_eq!(base_line.get("product_id"), Some(&Value::Int(3)));
        assert_eq!(base_line.get("quantity"), Some(&Value::from(2.0)));
        assert_eq!(base_line.get("price_unit"), Some(&Value::from(0.0)));
        assert_eq!(base_line.get("rate"), Some(&Value::from(1.0)));
        assert_eq!(base_line.get("sign"), Some(&Value::from(1.0)));
        assert_eq!(base_line.get("is_refund"), Some(&Value::Bool(false)));
        assert_eq!(base_line.get("special_mode"), Some(&Value::Bool(false)));
        assert_eq!(base_line.get("special_type"), Some(&Value::Bool(false)));
        assert_eq!(base_line.get("document_tax_mode"), Some(&Value::Bool(false)));
        assert_eq!(base_line.get("filter_tax_function"), Some(&Value::Null));
        assert_eq!(base_line.get("analytic_distribution"), Some(&Value::Null));
        // empty-recordset fallbacks travel as `False`
        assert_eq!(base_line.get("product_uom_id"), Some(&Value::Bool(false)));
        assert_eq!(base_line.get("tax_ids"), Some(&Value::Bool(false)));
        assert_eq!(base_line.get("partner_id"), Some(&Value::Bool(false)));
        assert_eq!(base_line.get("account_id"), Some(&Value::Bool(false)));
        assert_eq!(base_line.get("manual_tax_amounts"), Some(&Value::Bool(false)));
        // the kwargs spread first, then overridden by the explicit keys
        assert_eq!(base_line.get("record"), Some(&v!({"product_id": 3, "quantity": 2.0, "_private": "kept"})));
        assert_eq!(base_line.get("id"), Some(&Value::Int(0)));
        // the `_`-prefixed custom keys of a dict record are propagated
        assert_eq!(base_line.get("_private"), Some(&v!("kept")));
    }

    #[tokio::test]
    async fn test_prepare_base_line_kwargs_and_special_modes() {
        let (env, class) = fixture_env();
        let recs = tax_recs(&env, &class);
        let kwargs = vals! {
            "special_mode": "total_excluded",
            "special_type": "early_payment",
            "sign": -1.0,
            "computation_key": "down_payment_1",
        };
        let base_line = call_prepare(&recs, Value::Null, kwargs).await.unwrap();
        assert_eq!(base_line.get("special_mode"), Some(&v!("total_excluded")));
        assert_eq!(base_line.get("special_type"), Some(&v!("early_payment")));
        assert_eq!(base_line.get("sign"), Some(&Value::from(-1.0)));
        // computation_key comes from the kwargs
        assert_eq!(base_line.get("computation_key"), Some(&v!("down_payment_1")));
        // falsy kwargs normalize like Python (`kwargs.get('special_mode') or False`)
        let kwargs = vals! {"special_mode": Value::Bool(false), "special_type": Value::Null};
        let base_line = call_prepare(&recs, Value::Null, kwargs).await.unwrap();
        assert_eq!(base_line.get("special_mode"), Some(&Value::Bool(false)));
        assert_eq!(base_line.get("special_type"), Some(&Value::Bool(false)));
    }

    #[tokio::test]
    async fn test_prepare_tax_line_defaults() {
        let (env, class) = fixture_env();
        let recs = tax_recs(&env, &class);
        let ret = recs
            .call(
                "_prepare_tax_line_for_taxes_computation",
                &[v!({"amount_currency": 12.5, "balance": 3.0})],
                &vals! {"sign": -1.0},
            )
            .await
            .unwrap();
        let tax_line = req_object(&call_value(ret), "tax_line").unwrap().clone();
        assert_eq!(tax_line.get("amount_currency"), Some(&Value::from(12.5)));
        assert_eq!(tax_line.get("balance"), Some(&Value::from(3.0)));
        assert_eq!(tax_line.get("sign"), Some(&Value::from(-1.0)));
        assert_eq!(tax_line.get("tax_repartition_line_id"), Some(&Value::Bool(false)));
        assert_eq!(tax_line.get("group_tax_id"), Some(&Value::Bool(false)));
        assert_eq!(tax_line.get("tax_tag_ids"), Some(&Value::Bool(false)));
        assert_eq!(tax_line.get("id"), Some(&Value::Int(0)));
    }

    #[tokio::test]
    async fn test_turn_base_lines_is_refund_flag_off_dispatches_per_line() {
        let (env, class) = fixture_env();
        let recs = tax_recs(&env, &class);
        // the fixture's `_turn_base_line_is_refund_flag_off` stand-in echoes
        // the line back; the port must call it once per line and return the
        // list (the real method belongs to unit account-mdl-account_tax_2)
        let ret = recs
            .call(
                "_turn_base_lines_is_refund_flag_off",
                &[v!([v!({"is_refund": true}), v!({"is_refund": false})])],
                &Object::new(),
            )
            .await
            .unwrap();
        let lines = call_value(ret);
        let items = lines.as_slice().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0], v!({"is_refund": true}));
    }
}
