//! Port of the term-distribution methods of `AccountPaymentTerm`
//! (`odoo/addons/account/models/account_payment_term.py` lines 62-77 and
//! 134-271): `_get_amount_due_after_discount`, `_get_amount_by_date`,
//! `_compute_terms`, `_get_last_discount_date` and
//! `_get_last_discount_date_formatted`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::date_utils::{add, RelativeDelta};

use super::{
    cash_rounding_compute_difference, currency_is_zero, currency_round, f64_of, format_date_value,
    into_value, recs_of_value, ret_value,
};

/// `fields.Date.from_string(date_ref)` / `date_ref + relativedelta(...)`: the
/// date of a date `Value`; a non-date is a `TypeError`/`ValueError` in Python.
fn date_of_value(value: &Value) -> OdooResult<chrono::NaiveDate> {
    value.as_date().ok_or_else(|| {
        OdooError::internal(format!(
            "unsupported operand type for + relativedelta: {}",
            value.py_repr()
        ))
    })
}

method! {
    /// `_get_amount_due_after_discount(self, total_amount, tax_amount,
    /// currency=False, cash_rounding=False)` (account_payment_term.py:62):
    /// the amount still due when the early payment discount is applied.
    pub async fn _get_amount_due_after_discount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let total_amount: f64 = p.get("total_amount", 0.0)?;
        let tax_amount: f64 = p.get("tax_amount", 0.0)?;
        let currency_value: Value = p.get("currency", Value::Bool(false))?;
        let cash_rounding_value: Option<Value> = p.opt("cash_rounding")?;
        p.done()?;
        recs.ensure_one()?;
        // `currency = currency or self.currency_id`
        let currency_recs = recs_of_value(&currency_value, recs, "res.currency");
        let currency = if currency_recs.is_empty() {
            recs.recs("currency_id").await?
        } else {
            currency_recs
        };
        let cash_rounding = match &cash_rounding_value {
            Some(value) if value.is_truthy() => Some(recs_of_value(value, recs, "account.cash.rounding")),
            _ => None,
        };
        if recs.get("early_discount").await?.is_truthy() {
            let percentage = f64_of(&recs.get("discount_percentage").await?, "discount_percentage")? / 100.0;
            let computation = recs.get("early_pay_discount_computation").await?;
            let discount_amount_currency = if computation == v!("excluded") || computation == v!("mixed") {
                (total_amount - tax_amount) * percentage
            } else {
                total_amount * percentage
            };
            let mut amount_due = currency_round(&currency, total_amount - discount_amount_currency).await?;
            if let Some(cash_rounding) = &cash_rounding {
                let difference = cash_rounding_compute_difference(cash_rounding, &currency, amount_due).await?;
                if !currency_is_zero(&currency, difference).await? {
                    amount_due = currency_round(&currency, amount_due + difference).await?;
                }
            }
            return Ok(Ret::Value(Value::from(amount_due)));
        }
        Ok(Ret::Value(Value::from(total_amount)))
    }
}

method! {
    /// `_get_amount_by_date(self, terms)` (account_payment_term.py:134):
    ///
    /// Returns a dictionary with the amount for each date of the payment term
    /// (grouped by date, discounted percentage and discount last date,
    /// sorted by date and ignoring null amounts).
    ///
    /// Python keys the dict by `frozendict({'date': term['date']})`; the port
    /// keys it by the canonical JSON of the date (the callers iterate the
    /// values only).
    pub async fn _get_amount_by_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let terms_value: Value = p.get("terms", Value::Null)?;
        p.done()?;
        let terms = terms_value
            .as_object()
            .ok_or_else(|| OdooError::internal("terms must be a dict of payment term values"))?;
        let line_ids = terms
            .get("line_ids")
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'line_ids'"))?;
        let mut terms_lines = line_ids
            .as_slice()
            .map(<[Value]>::to_vec)
            .ok_or_else(|| OdooError::internal("KeyError: 'line_ids' is not a list"))?;
        // `sorted(terms["line_ids"], key=lambda t: t.get('date'))` — a stable
        // sort on the date (a missing date sorts first, like `None`)
        terms_lines.sort_by(|a, b| {
            a.get("date").and_then(Value::as_date).cmp(&b.get("date").and_then(Value::as_date))
        });
        let mut amount_by_date: Vec<(String, Object)> = Vec::new();
        for term in &terms_lines {
            let date =
                term.get("date").cloned().ok_or_else(|| OdooError::internal("KeyError: 'date'"))?;
            // `frozendict({'date': term['date']})`: one group per date value
            let key = date.to_json().to_string();
            let position = match amount_by_date.iter().position(|(group_key, _)| *group_key == key) {
                Some(position) => position,
                None => {
                    let mut results = Object::new();
                    results.insert("date".into(), Value::from(format_date_value(recs, &date).await?));
                    results.insert("amount".into(), v!(0.0));
                    amount_by_date.push((key, results));
                    amount_by_date.len() - 1
                }
            };
            let foreign_amount = term
                .get("foreign_amount")
                .and_then(Value::to_f64)
                .ok_or_else(|| OdooError::internal("KeyError: 'foreign_amount'"))?;
            let results = &mut amount_by_date[position].1;
            let amount = results.get("amount").and_then(Value::to_f64).unwrap_or(0.0);
            results.insert("amount".into(), Value::from(amount + foreign_amount));
        }
        let result = amount_by_date
            .into_iter()
            .map(|(key, results)| (key, Value::Object(results)))
            .collect::<Object>();
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_compute_terms(self, date_ref, currency, company, tax_amount,
    /// tax_amount_currency, sign, untaxed_amount, untaxed_amount_currency,
    /// cash_rounding=None)` (account_payment_term.py:169).
    ///
    /// Get the distribution of this payment term.
    ///
    /// * `date_ref`: The move date to take into account
    /// * `currency`: the move's currency
    /// * `company`: the company issuing the move
    /// * `tax_amount`: the signed tax amount for the move
    /// * `tax_amount_currency`: the signed tax amount for the move in the move's currency
    /// * `untaxed_amount`: the signed untaxed amount for the move
    /// * `untaxed_amount_currency`: the signed untaxed amount for the move in the move's currency
    /// * `sign`: the sign of the move
    /// * `cash_rounding`: the cash rounding that should be applied (or None).
    ///   We assume that the input total in move currency (tax_amount_currency + untaxed_amount_currency) is already cash rounded.
    ///   The cash rounding does not change the totals: Consider the sum of all the computed payment term amounts in move / company currency.
    ///   It is the same as the input total in move / company currency.
    pub async fn _compute_terms(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date_ref: Value = p.get("date_ref", Value::Bool(false))?;
        let currency_value: Value = p.get("currency", Value::Bool(false))?;
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let tax_amount: f64 = p.get("tax_amount", 0.0)?;
        let tax_amount_currency: f64 = p.get("tax_amount_currency", 0.0)?;
        let sign: f64 = p.get("sign", 1.0)?;
        let untaxed_amount: f64 = p.get("untaxed_amount", 0.0)?;
        let untaxed_amount_currency: f64 = p.get("untaxed_amount_currency", 0.0)?;
        let cash_rounding_value: Option<Value> = p.opt("cash_rounding")?;
        p.done()?;
        recs.ensure_one()?;
        let currency = recs_of_value(&currency_value, recs, "res.currency");
        let company = recs_of_value(&company_value, recs, "res.company");
        let cash_rounding = match &cash_rounding_value {
            Some(value) if value.is_truthy() => Some(recs_of_value(value, recs, "account.cash.rounding")),
            _ => None,
        };
        let company_currency = company.recs("currency_id").await?;
        let total_amount = tax_amount + untaxed_amount;
        let total_amount_currency = tax_amount_currency + untaxed_amount_currency;
        let rate = if total_amount != 0.0 { (total_amount_currency / total_amount).abs() } else { 0.0 };

        let early_discount = recs.get("early_discount").await?.is_truthy();
        let discount_percentage_field = f64_of(&recs.get("discount_percentage").await?, "discount_percentage")?;
        let discount_days = recs.get("discount_days").await?.to_i64().unwrap_or(0);

        let mut pay_term = Object::new();
        pay_term.insert("total_amount".into(), Value::from(total_amount));
        pay_term.insert(
            "discount_percentage".into(),
            Value::from(if early_discount { discount_percentage_field } else { 0.0 }),
        );
        let discount_date = if early_discount {
            // `date_ref + relativedelta(days=(self.discount_days or 0))`
            let date = date_of_value(&date_ref)?;
            Value::from(add(date, RelativeDelta::days(discount_days))?)
        } else {
            Value::Bool(false)
        };
        pay_term.insert("discount_date".into(), discount_date);
        pay_term.insert("discount_balance".into(), v!(0));
        pay_term.insert("line_ids".into(), Value::from_vec(Vec::<Value>::new()));

        if early_discount {
            // Early discount is only available on single line, 100% payment terms.
            let discount_percentage = discount_percentage_field / 100.0;
            let computation = recs.get("early_pay_discount_computation").await?;
            let excluded_or_mixed = computation == v!("excluded") || computation == v!("mixed");
            let discount_balance = if excluded_or_mixed {
                currency_round(&company_currency, total_amount - untaxed_amount * discount_percentage).await?
            } else {
                currency_round(&company_currency, total_amount * (1.0 - discount_percentage)).await?
            };
            let mut discount_amount_currency = if excluded_or_mixed {
                currency_round(&currency, total_amount_currency - untaxed_amount_currency * discount_percentage).await?
            } else {
                currency_round(&currency, total_amount_currency * (1.0 - discount_percentage)).await?
            };
            pay_term.insert("discount_balance".into(), Value::from(discount_balance));
            pay_term.insert("discount_amount_currency".into(), Value::from(discount_amount_currency));

            if let Some(cash_rounding) = &cash_rounding {
                let difference =
                    cash_rounding_compute_difference(cash_rounding, &currency, discount_amount_currency).await?;
                if !currency_is_zero(&currency, difference).await? {
                    discount_amount_currency += difference;
                    pay_term.insert("discount_amount_currency".into(), Value::from(discount_amount_currency));
                    let discount_balance = if rate != 0.0 {
                        currency_round(&company_currency, discount_amount_currency / rate).await?
                    } else {
                        0.0
                    };
                    pay_term.insert("discount_balance".into(), Value::from(discount_balance));
                }
            }
        }

        let mut residual_amount = total_amount;
        let mut residual_amount_currency = total_amount_currency;

        let lines = recs.recs("line_ids").await?;
        let line_count = lines.len();
        let mut term_lines: Vec<Value> = Vec::with_capacity(line_count);
        for (index, line) in lines.iter().enumerate() {
            let due_date = into_value(line.call("_get_due_date", &[date_ref.clone()], &Object::new()).await?);
            let mut term_vals = Object::new();
            term_vals.insert("date".into(), due_date);
            term_vals.insert("company_amount".into(), v!(0));
            term_vals.insert("foreign_amount".into(), v!(0));

            // The last line is always the balance, no matter the type
            let on_balance_line = index + 1 == line_count;
            if on_balance_line {
                term_vals.insert("company_amount".into(), Value::from(residual_amount));
                term_vals.insert("foreign_amount".into(), Value::from(residual_amount_currency));
            } else {
                let value = line.get("value").await?;
                let value_amount = f64_of(&line.get("value_amount").await?, "value_amount")?;
                if value == v!("fixed") {
                    // Fixed amounts
                    let company_amount = if rate != 0.0 {
                        sign * currency_round(&company_currency, value_amount / rate).await?
                    } else {
                        0.0
                    };
                    term_vals.insert("company_amount".into(), Value::from(company_amount));
                    let foreign_amount = sign * currency_round(&currency, value_amount).await?;
                    term_vals.insert("foreign_amount".into(), Value::from(foreign_amount));
                } else {
                    // Percentage amounts
                    let line_amount =
                        currency_round(&company_currency, total_amount * (value_amount / 100.0)).await?;
                    let line_amount_currency =
                        currency_round(&currency, total_amount_currency * (value_amount / 100.0)).await?;
                    term_vals.insert("company_amount".into(), Value::from(line_amount));
                    term_vals.insert("foreign_amount".into(), Value::from(line_amount_currency));
                }
            }

            if let Some(cash_rounding) = &cash_rounding {
                if !on_balance_line {
                    // The value `residual_amount_currency` is always cash rounded (in case of cash rounding).
                    //   * We assume `total_amount_currency` is cash rounded.
                    //   * We only subtract cash rounded amounts.
                    // Thus the balance line is cash rounded.
                    let foreign_amount = term_vals
                        .get("foreign_amount")
                        .and_then(Value::to_f64)
                        .ok_or_else(|| OdooError::internal("the term foreign amount is not a float"))?;
                    let difference =
                        cash_rounding_compute_difference(cash_rounding, &currency, foreign_amount).await?;
                    if !currency_is_zero(&currency, difference).await? {
                        let foreign_amount = foreign_amount + difference;
                        term_vals.insert("foreign_amount".into(), Value::from(foreign_amount));
                        let company_amount = if rate != 0.0 {
                            currency_round(&company_currency, foreign_amount / rate).await?
                        } else {
                            0.0
                        };
                        term_vals.insert("company_amount".into(), Value::from(company_amount));
                    }
                }
            }

            let company_amount = term_vals
                .get("company_amount")
                .and_then(Value::to_f64)
                .ok_or_else(|| OdooError::internal("the term company amount is not a float"))?;
            let foreign_amount = term_vals
                .get("foreign_amount")
                .and_then(Value::to_f64)
                .ok_or_else(|| OdooError::internal("the term foreign amount is not a float"))?;
            residual_amount -= company_amount;
            residual_amount_currency -= foreign_amount;
            term_lines.push(Value::Object(term_vals));
        }
        pay_term.insert("line_ids".into(), Value::from_vec(term_lines));

        Ok(Ret::Value(Value::Object(pay_term)))
    }
}

method! {
    /// `_get_last_discount_date(self, date_ref)` (account_payment_term.py:261):
    /// the last date the early payment discount applies on (`False` when the
    /// term has no discount, `None` without a reference date).
    pub async fn _get_last_discount_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date_ref: Value = p.get("date_ref", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        if !date_ref.is_truthy() {
            return Ok(Ret::Value(Value::Null));
        }
        if recs.get("early_discount").await?.is_truthy() {
            // `relativedelta(days=self.discount_days or 0)`
            let discount_days = recs.get("discount_days").await?.to_i64().unwrap_or(0);
            let date = date_of_value(&date_ref)?;
            let last = add(date, RelativeDelta::days(discount_days))?;
            return Ok(Ret::Value(Value::from(last)));
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_get_last_discount_date_formatted(self, date_ref)`
    /// (account_payment_term.py:267): the last discount date in the
    /// environment language (`None` without a reference date).
    pub async fn _get_last_discount_date_formatted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date_ref: Value = p.get("date_ref", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        if !date_ref.is_truthy() {
            return Ok(Ret::Value(Value::Null));
        }
        let last = ret_value(
            recs.call("_get_last_discount_date", &[date_ref], &Object::new()).await?,
            "account.payment.term._get_last_discount_date",
        )?;
        Ok(Ret::Value(Value::from(format_date_value(recs, &last).await?)))
    }
}

// ---------------------------------------------------------------------------
// Tests (the term distribution is pure logic once the fields are in the
// cache; the fixtures below use a null-cursor environment, a fake `res.lang`
// (`en_US`) and a fake `res.currency` rounding at 2 decimals, like the real
// `res.currency` does through `float_round`).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::AccountPaymentTerm;
    use chrono::NaiveDate;
    use std::collections::HashMap;
    use std::sync::Arc as StdArc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::SelectionSpec as TestSelectionSpec;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;
    use odoo_tools::float_utils::{float_round, RoundingMethod};

    /// A field of ``model`` with the attributes the registry composition
    /// computes ([`FieldDef::setup_attrs`]).
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// A `block_on` for the async tests: the futures never await real I/O, so
    /// a poll loop with a no-op waker is enough.
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        use std::task::{Context, Poll, Wake, Waker};
        struct NoopWake;
        impl Wake for NoopWake {
            fn wake(self: StdArc<Self>) {}
        }
        let waker = Waker::from(StdArc::new(NoopWake));
        let mut cx = Context::from_waker(&waker);
        let mut fut = Box::pin(fut);
        loop {
            match fut.as_mut().poll(&mut cx) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    // `res.currency.round(amount)` (res_currency.py): the 2-decimal
    // `float_round` the test currencies use.
    odoo_orm::method! {
        async fn round(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
            let mut p = Params::new(args, kwargs);
            let amount: f64 = p.get("amount", 0.0)?;
            let _precision_digits = p.opt::<i64>("precision_digits")?;
            let _rounding_method = p.opt::<String>("rounding_method")?;
            p.done()?;
            Ok(Ret::Value(Value::from(float_round(amount, Some(2), None, RoundingMethod::HalfUp)?)))
        }
    }

    // `res.currency.is_zero(amount)` (res_currency.py): `float_is_zero` at
    // the currency precision.
    odoo_orm::method! {
        async fn is_zero(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
            let mut p = Params::new(args, kwargs);
            let amount: f64 = p.get("amount", 0.0)?;
            p.done()?;
            Ok(Ret::Value(Value::Bool(amount.abs() < 0.005)))
        }
    }

    // `res.lang._get_data(code=...)`: the `en_US` data the formatting
    // helpers read.
    odoo_orm::method! {
        async fn _get_data(_recs: &Records, _args: &[Value], kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
            let mut p = Params::new(_args, kwargs);
            let code: String = p.get("code", "en_US".to_string())?;
            p.done()?;
            if code != "en_US" {
                return Ok(Ret::Value(Value::Bool(false)));
            }
            Ok(Ret::Value(Value::Object(vals! {
                "id": 1,
                "code": "en_US",
                "date_format": "%m/%d/%Y",
                "time_format": "%H:%M:%S",
                "decimal_point": ".",
                "thousands_sep": ",",
                "grouping": "[3, 0]",
            })))
        }
    }

    /// The registry of the test: `account.payment.term`,
    /// `account.payment.term.line`, the fake `res.currency`/`res.company`/
    /// `res.lang`, in a null-cursor environment.
    fn term_recs() -> Records {
        let mut registry = Registry::init("account_payment_term_terms", Vec::new());

        let mut line = ModelClass::new("account.payment.term.line", ModelMeta::new("account.payment.term.line"));
        line.fields.insert("id".into(), defined("account.payment.term.line", FieldDef::id()));
        line.fields.insert(
            "value".into(),
            defined(
                "account.payment.term.line",
                FieldDef::selection(
                    "value",
                    TestSelectionSpec::Static(vec![
                        ("percent".into(), "Percent".into()),
                        ("fixed".into(), "Fixed".into()),
                    ]),
                ),
            ),
        );
        line.fields.insert(
            "value_amount".into(),
            defined("account.payment.term.line", FieldDef::float("value_amount")),
        );
        line.fields.insert(
            "delay_type".into(),
            defined(
                "account.payment.term.line",
                FieldDef::selection(
                    "delay_type",
                    TestSelectionSpec::Static(vec![("days_after".into(), "Days after invoice date".into())]),
                ),
            ),
        );
        line.fields.insert("nb_days".into(), defined("account.payment.term.line", FieldDef::integer("nb_days")));
        line.fields.insert(
            "days_next_month".into(),
            defined("account.payment.term.line", FieldDef::char("days_next_month")),
        );
        line.fields.insert(
            "payment_id".into(),
            defined(
                "account.payment.term.line",
                FieldDef::many2one("payment_id", "account.payment.term"),
            ),
        );
        for fname in ["create_uid", "write_uid"] {
            line.fields.insert(
                fname.into(),
                defined("account.payment.term.line", FieldDef::many2one(fname, "res.users")),
            );
        }
        for fname in ["create_date", "write_date"] {
            line.fields.insert(fname.into(), defined("account.payment.term.line", FieldDef::datetime(fname)));
        }
        let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
        // the `_get_due_date` of the line model (sibling module)
        for method in super::super::line::AccountPaymentTermLine.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            line.methods.insert(name, StdArc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("account.payment.term.line", StdArc::new(line));

        let mut class = ModelClass::new("account.payment.term", ModelMeta::new("account.payment.term"));
        class.fields.insert("id".into(), defined("account.payment.term", FieldDef::id()));
        class.fields.insert(
            "early_discount".into(),
            defined("account.payment.term", FieldDef::boolean("early_discount")),
        );
        class.fields.insert(
            "discount_percentage".into(),
            defined("account.payment.term", FieldDef::float("discount_percentage")),
        );
        class.fields
            .insert("discount_days".into(), defined("account.payment.term", FieldDef::integer("discount_days")));
        class.fields.insert(
            "early_pay_discount_computation".into(),
            defined(
                "account.payment.term",
                FieldDef::selection(
                    "early_pay_discount_computation",
                    TestSelectionSpec::Static(vec![
                        ("included".into(), "On early payment".into()),
                        ("excluded".into(), "Never".into()),
                        ("mixed".into(), "Always (upon invoice)".into()),
                    ]),
                ),
            ),
        );
        class.fields.insert(
            "currency_id".into(),
            defined("account.payment.term", FieldDef::many2one("currency_id", "res.currency")),
        );
        class.fields.insert(
            "line_ids".into(),
            defined(
                "account.payment.term",
                FieldDef::one2many("line_ids", "account.payment.term.line", "payment_id"),
            ),
        );
        for fname in ["create_uid", "write_uid"] {
            class.fields.insert(
                fname.into(),
                defined("account.payment.term", FieldDef::many2one(fname, "res.users")),
            );
        }
        for fname in ["create_date", "write_date"] {
            class.fields.insert(fname.into(), defined("account.payment.term", FieldDef::datetime(fname)));
        }
        let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
        for method in AccountPaymentTerm.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, StdArc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("account.payment.term", StdArc::new(class));

        // the fake `res.currency` (2-decimal rounding)
        let mut currency = ModelClass::new("res.currency", ModelMeta::new("res.currency"));
        currency.fields.insert("id".into(), defined("res.currency", FieldDef::id()));
        currency.fields.insert(
            "decimal_places".into(),
            defined("res.currency", FieldDef::integer("decimal_places")),
        );
        currency.methods.insert(
            "round".to_string(),
            StdArc::new(MethodChain::from_methods(vec![Method::new("round", round)])),
        );
        currency.methods.insert(
            "is_zero".to_string(),
            StdArc::new(MethodChain::from_methods(vec![Method::new("is_zero", is_zero)])),
        );
        registry.set_model("res.currency", StdArc::new(currency));

        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        company.fields.insert("id".into(), defined("res.company", FieldDef::id()));
        company.fields.insert(
            "currency_id".into(),
            defined("res.company", FieldDef::many2one("currency_id", "res.currency")),
        );
        registry.set_model("res.company", StdArc::new(company));

        let mut lang = ModelClass::new("res.lang", ModelMeta::new("res.lang"));
        lang.methods.insert(
            "_get_data".to_string(),
            StdArc::new(MethodChain::from_methods(vec![Method::new("_get_data", _get_data)])),
        );
        registry.set_model("res.lang", StdArc::new(lang));

        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), defined("res.users", FieldDef::id()));
        registry.set_model("res.users", StdArc::new(users));

        // the fake `decimal.precision` ('Payment Terms' is 2 digits in the
        // Odoo data)
        odoo_orm::method! {
            async fn precision_get(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
                let mut p = Params::new(args, kwargs);
                let _application: String = p.get("application", String::new())?;
                p.done()?;
                Ok(Ret::Value(v!(2)))
            }
        }
        let mut precision = ModelClass::new("decimal.precision", ModelMeta::new("decimal.precision"));
        precision.methods.insert(
            "precision_get".to_string(),
            StdArc::new(MethodChain::from_methods(vec![Method::new("precision_get", precision_get)])),
        );
        registry.set_model("decimal.precision", StdArc::new(precision));

        let env = Environment::null_cursor(StdArc::new(registry));
        env.model("account.payment.term")
    }

    /// The default test term: two 30%/70% percent lines, currency 1, no early
    /// discount.
    fn percent_term() -> Records {
        let recs = term_recs();
        let currency = recs.env().model("res.currency").browse(Id::Db(1));
        block_on(async {
            currency.update_cache(vals! {"decimal_places": 2}, false).await.unwrap();
        });
        let company = recs.env().model("res.company").browse(Id::Db(1));
        block_on(async {
            company.update_cache(vals! {"currency_id": v!(1)}, false).await.unwrap();
        });
        let term = recs.browse(Id::Db(1));
        block_on(async {
            term.update_cache(
                vals! {
                    "early_discount": false,
                    "discount_percentage": 2.0,
                    "discount_days": 10,
                    "early_pay_discount_computation": "included",
                    "currency_id": v!(1),
                    "line_ids": v!([1, 2]),
                },
                false,
            )
            .await
            .unwrap();
            let line1 = recs.env().model("account.payment.term.line").browse(Id::Db(1));
            line1.update_cache(
                vals! {"value": "percent", "value_amount": 30.0, "delay_type": "days_after", "nb_days": 0},
                false,
            )
            .await
            .unwrap();
            let line2 = recs.env().model("account.payment.term.line").browse(Id::Db(2));
            line2.update_cache(
                vals! {"value": "percent", "value_amount": 70.0, "delay_type": "days_after", "nb_days": 30},
                false,
            )
            .await
            .unwrap();
        });
        term
    }

    fn date(y: i32, m: u32, d: u32) -> Value {
        Value::from(NaiveDate::from_ymd_opt(y, m, d).unwrap())
    }

    /// `_compute_terms(date_ref=2024-01-15, ..., untaxed_amount=1000.0, sign=1)`
    /// for ``term``.
    fn compute_terms(term: &Records) -> Object {
        block_on(async {
            let result = term
                .call(
                    "_compute_terms",
                    &[],
                    &vals! {
                        "date_ref": date(2024, 1, 15),
                        "currency": v!(1),
                        "company": v!(1),
                        "tax_amount": 0,
                        "tax_amount_currency": 0,
                        "untaxed_amount": 1000.0,
                        "untaxed_amount_currency": 1000.0,
                        "sign": 1,
                    },
                )
                .await
                .unwrap();
            let value = super::ret_value(result, "_compute_terms").unwrap();
            value.as_object().cloned().unwrap()
        })
    }

    #[test]
    fn test_compute_terms_percent_lines() {
        // account_payment_term.py:169-254: the 30% line takes its percentage,
        // the last line is the balance; with the same currency everywhere the
        // amounts match the currency amounts
        let pay_term = compute_terms(&percent_term());
        assert_eq!(pay_term.get("total_amount").and_then(Value::to_f64), Some(1000.0));
        assert_eq!(pay_term.get("discount_percentage").and_then(Value::to_f64), Some(0.0));
        assert_eq!(pay_term.get("discount_date"), Some(&Value::Bool(false)));
        assert_eq!(pay_term.get("discount_balance"), Some(&v!(0)));
        let lines = pay_term.get("line_ids").and_then(Value::as_slice).unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].get("date"), Some(&date(2024, 1, 15)));
        assert_eq!(lines[0].get("company_amount").and_then(Value::to_f64), Some(300.0));
        assert_eq!(lines[0].get("foreign_amount").and_then(Value::to_f64), Some(300.0));
        assert_eq!(lines[1].get("date"), Some(&date(2024, 2, 14)));
        assert_eq!(lines[1].get("company_amount").and_then(Value::to_f64), Some(700.0));
        assert_eq!(lines[1].get("foreign_amount").and_then(Value::to_f64), Some(700.0));
    }

    #[test]
    fn test_compute_terms_early_discount() {
        // account_payment_term.py:198-212: the discount on the single 100%
        // line, computation 'included'
        let recs = term_recs();
        let currency = recs.env().model("res.currency").browse(Id::Db(1));
        block_on(async {
            currency.update_cache(vals! {"decimal_places": 2}, false).await.unwrap();
        });
        let company = recs.env().model("res.company").browse(Id::Db(1));
        block_on(async {
            company.update_cache(vals! {"currency_id": v!(1)}, false).await.unwrap();
        });
        let term = recs.browse(Id::Db(1));
        block_on(async {
            term.update_cache(
                vals! {
                    "early_discount": true,
                    "discount_percentage": 2.0,
                    "discount_days": 10,
                    "early_pay_discount_computation": "included",
                    "currency_id": v!(1),
                    "line_ids": v!([1]),
                },
                false,
            )
            .await
            .unwrap();
            let line1 = recs.env().model("account.payment.term.line").browse(Id::Db(1));
            line1.update_cache(
                vals! {"value": "percent", "value_amount": 100.0, "delay_type": "days_after", "nb_days": 0},
                false,
            )
            .await
            .unwrap();
        });
        let pay_term = compute_terms(&term);
        assert_eq!(pay_term.get("discount_percentage").and_then(Value::to_f64), Some(2.0));
        // `date_ref + relativedelta(days=10)`
        assert_eq!(pay_term.get("discount_date"), Some(&date(2024, 1, 25)));
        // `total * (1 - 2%)`, rounded
        assert_eq!(pay_term.get("discount_balance").and_then(Value::to_f64), Some(980.0));
        assert_eq!(pay_term.get("discount_amount_currency").and_then(Value::to_f64), Some(980.0));
    }

    #[test]
    fn test_get_amount_by_date() {
        // account_payment_term.py:134-152: group the lines by date, in the
        // sorted date order, accumulating the amounts
        block_on(async {
            let recs = term_recs();
            let terms = v!({
                "line_ids": v!([
                    v!({"date": date(2024, 2, 14), "foreign_amount": 700.0}),
                    v!({"date": date(2024, 1, 15), "foreign_amount": 300.0}),
                    v!({"date": date(2024, 1, 15), "foreign_amount": 50.0}),
                ])
            });
            let result = super::ret_value(
                recs.call("_get_amount_by_date", &[terms], &Object::new()).await.unwrap(),
                "_get_amount_by_date",
            )
            .unwrap();
            let groups = result.as_object().unwrap();
            assert_eq!(groups.len(), 2, "the two lines of the same date group together");
            let mut groups = groups.iter();
            let (_, first) = groups.next().unwrap();
            assert_eq!(first.get("date").map(Value::to_string).unwrap(), "01/15/2024");
            assert_eq!(first.get("amount").and_then(Value::to_f64), Some(350.0));
            let (_, second) = groups.next().unwrap();
            assert_eq!(second.get("date").map(Value::to_string).unwrap(), "02/14/2024");
            assert_eq!(second.get("amount").and_then(Value::to_f64), Some(700.0));
        });
    }

    #[test]
    fn test_get_amount_due_after_discount() {
        // account_payment_term.py:62-77
        block_on(async {
            let term = percent_term();
            // no early discount: the total comes back unchanged
            let amount = super::ret_value(
                term
                    .call("_get_amount_due_after_discount", &[v!(1000.0), v!(100.0)], &Object::new())
                    .await
                    .unwrap(),
                "_get_amount_due_after_discount",
            )
            .unwrap();
            assert_eq!(amount.to_f64(), Some(1000.0));

            // with the discount and computation 'included': the whole total is
            // discounted
            term.update_cache(vals! {"early_discount": true}, false).await.unwrap();
            let amount = super::ret_value(
                term
                    .call("_get_amount_due_after_discount", &[v!(1000.0), v!(100.0)], &Object::new())
                    .await
                    .unwrap(),
                "_get_amount_due_after_discount",
            )
            .unwrap();
            assert_eq!(amount.to_f64(), Some(980.0)); // 1000 * (1 - 2%)

            // computation 'excluded': the discount applies on the untaxed part
            term.update_cache(vals! {"early_pay_discount_computation": "excluded"}, false).await.unwrap();
            let amount = super::ret_value(
                term
                    .call("_get_amount_due_after_discount", &[v!(1000.0), v!(100.0)], &Object::new())
                    .await
                    .unwrap(),
                "_get_amount_due_after_discount",
            )
            .unwrap();
            assert_eq!(amount.to_f64(), Some(982.0)); // 1000 - (1000 - 100) * 2%
        });
    }

    #[test]
    fn test_get_last_discount_date() {
        // account_payment_term.py:261-271
        block_on(async {
            let term = percent_term();
            // no reference date: None
            let last = super::ret_value(
                term.call("_get_last_discount_date", &[Value::Bool(false)], &Object::new()).await.unwrap(),
                "_get_last_discount_date",
            )
            .unwrap();
            assert!(last.is_null());
            // no early discount: False
            let last = super::ret_value(
                term.call("_get_last_discount_date", &[date(2024, 1, 15)], &Object::new()).await.unwrap(),
                "_get_last_discount_date",
            )
            .unwrap();
            assert_eq!(last, Value::Bool(false));
            // with the discount: date_ref + 10 days
            term.update_cache(vals! {"early_discount": true}, false).await.unwrap();
            let last = super::ret_value(
                term.call("_get_last_discount_date", &[date(2024, 1, 15)], &Object::new()).await.unwrap(),
                "_get_last_discount_date",
            )
            .unwrap();
            assert_eq!(last, date(2024, 1, 25));
            // the formatted form
            let formatted = super::ret_value(
                term
                    .call("_get_last_discount_date_formatted", &[date(2024, 1, 15)], &Object::new())
                    .await
                    .unwrap(),
                "_get_last_discount_date_formatted",
            )
            .unwrap();
            assert_eq!(formatted.to_string(), "01/25/2024");
        });
    }

    #[test]
    fn test_check_lines_constraints() {
        // account_payment_term.py:155-167
        block_on(async {
            let term = percent_term();
            // 30% + 70% = 100%: the constraint passes
            term.call("_check_lines", &[], &Object::new()).await.unwrap();

            // a single line at 70% is refused
            let recs = term_recs();
            let currency = recs.env().model("res.currency").browse(Id::Db(1));
            currency.update_cache(vals! {"decimal_places": 2}, false).await.unwrap();
            let bad = recs.browse(Id::Db(1));
            bad.update_cache(
                vals! {
                    "early_discount": false,
                    "discount_percentage": 2.0,
                    "discount_days": 10,
                    "currency_id": v!(1),
                    "line_ids": v!([1]),
                },
                false,
            )
            .await
            .unwrap();
            let line = recs.env().model("account.payment.term.line").browse(Id::Db(1));
            line.update_cache(vals! {"value": "percent", "value_amount": 70.0}, false).await.unwrap();
            let error = bad.call("_check_lines", &[], &Object::new()).await.unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("The Payment Term must have at least one percent line and the sum of the percent must be 100%."),
                "{error}"
            );

            // the early discount requires a single line
            bad.update_cache(
                vals! {"early_discount": true, "line_ids": v!([1])},
                false,
            )
            .await
            .unwrap();
            line.update_cache(vals! {"value": "percent", "value_amount": 100.0}, false).await.unwrap();
            bad.call("_check_lines", &[], &Object::new()).await.unwrap();
            bad.update_cache(vals! {"discount_percentage": 0.0}, false).await.unwrap();
            let error = bad.call("_check_lines", &[], &Object::new()).await.unwrap_err();
            assert!(error.to_string().contains("The Early Payment Discount must be strictly positive"), "{error}");
            bad.update_cache(vals! {"discount_percentage": 2.0, "discount_days": 0}, false).await.unwrap();
            let error = bad.call("_check_lines", &[], &Object::new()).await.unwrap_err();
            assert!(error.to_string().contains("The Early Payment Discount days must be strictly positive"), "{error}");
        });
    }
}
