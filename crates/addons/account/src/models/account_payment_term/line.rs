//! Port of `AccountPaymentTermLine`
//! (`odoo/addons/account/models/account_payment_term.py` lines 274-360): the
//! `account.payment.term.line` model and its methods.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_tools::date_utils::{add, end_of, RelativeDelta};

/// `class AccountPaymentTermLine(models.Model)`
/// (account_payment_term.py:274): one installment line of a payment term
/// (`_name = 'account.payment.term.line'`, `_order = "id"`).
pub struct AccountPaymentTermLine;

impl ModelDef for AccountPaymentTermLine {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.payment.term.line") // _name
            .description("Payment Terms Line")       // _description
            .order("id")                             // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::selection(
                "value",
                SelectionSpec::Static(vec![
                    ("percent".into(), "Percent".into()),
                    ("fixed".into(), "Fixed".into()),
                ]),
            )
            .required(true)
            .default(v!("percent"))
            .help("Select here the kind of valuation related to this payment terms line."),
            FieldDef::float("value_amount").string("Due").digits("Payment Terms")
                .help("For percent enter a ratio between 0-100.")
                .compute("_compute_value_amount")
                .store(true)
                .readonly(false),
            FieldDef::selection(
                "delay_type",
                SelectionSpec::Static(vec![
                    ("days_after".into(), "Days after invoice date".into()),
                    ("days_after_end_of_month".into(), "Days after end of month".into()),
                    ("days_after_end_of_next_month".into(), "Days after end of next month".into()),
                    ("days_end_of_month_on_the".into(), "Days end of month on the".into()),
                ]),
            )
            .required(true)
            .default(v!("days_after")),
            FieldDef::boolean("display_days_next_month").compute("_compute_display_days_next_month"),
            FieldDef::char("days_next_month")
                .string("Days on the next month")
                .readonly(false)
                .default(v!("10"))
                .size(2),
            FieldDef::integer("nb_days")
                .string("Days")
                .readonly(false)
                .store(true)
                .compute("_compute_days"),
            FieldDef::many2one("payment_id", "account.payment.term")
                .string("Payment Terms")
                .required(true)
                .index(true)
                .ondelete("cascade"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_due_date", _get_due_date),
            // @api.constrains('days_next_month')
            Method::new("_check_valid_char_value", _check_valid_char_value).constrains(&["days_next_month"]),
            // @api.depends('delay_type')
            Method::new("_compute_display_days_next_month", _compute_display_days_next_month)
                .depends(&["delay_type"]),
            // @api.constrains('value', 'value_amount')
            Method::new("_check_percent", _check_percent).constrains(&["value", "value_amount"]),
            // @api.depends('payment_id')
            Method::new("_compute_days", _compute_days).depends(&["payment_id"]),
            // @api.depends('payment_id')
            Method::new("_compute_value_amount", _compute_value_amount).depends(&["payment_id"]),
        ]
    }
}

method! {
    /// `_get_due_date(self, date_ref)` (account_payment_term.py:303): the due
    /// date of the line, from the reference date and the delay type.
    pub async fn _get_due_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date_ref: Value = p.get("date_ref", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        // `fields.Date.from_string(date_ref) or fields.Date.context_today(self)`
        let due_date = match date_ref.as_date() {
            Some(date) => date,
            None if !date_ref.is_truthy() => date_context_today(recs, None).await?,
            None => {
                return Err(OdooError::internal(format!(
                    "Invalid date value {} passed to _get_due_date",
                    date_ref.py_repr()
                )))
            }
        };
        let nb_days = recs
            .get("nb_days")
            .await?
            .to_i64()
            .ok_or_else(|| OdooError::internal("nb_days is not an int"))?;
        let delay_type = recs.get("delay_type").await?;
        if delay_type == v!("days_after_end_of_month") {
            return Ok(Ret::Value(Value::from(add(end_of(due_date, "month")?, RelativeDelta::days(nb_days))?)));
        } else if delay_type == v!("days_after_end_of_next_month") {
            let next_month = add(due_date, RelativeDelta::months(1))?;
            return Ok(Ret::Value(Value::from(add(
                end_of(next_month, "month")?,
                RelativeDelta::days(nb_days),
            )?)));
        } else if delay_type == v!("days_end_of_month_on_the") {
            // `int(self.days_next_month)`, `except ValueError: days_next_month = 1`
            // (`int(False)` is 0, `int(None)` is a `TypeError`)
            let raw = recs.get("days_next_month").await?;
            let days_next_month = match &raw {
                Value::Bool(false) => 0,
                Value::Null => {
                    return Err(OdooError::internal(
                        "int() argument must be a string or a number, not 'NoneType'",
                    ))
                }
                other => other.to_string().trim().parse().unwrap_or(1),
            };
            if days_next_month <= 0 {
                let shifted = add(due_date, RelativeDelta::days(nb_days))?;
                return Ok(Ret::Value(Value::from(end_of(shifted, "month")?)));
            }
            // `due_date + relativedelta(days=self.nb_days) +
            //  relativedelta(months=1, day=days_next_month)`
            let shifted = add(due_date, RelativeDelta::days(nb_days))?;
            let due = add(
                shifted,
                RelativeDelta { months: 1, day: Some(days_next_month as u32), ..Default::default() },
            )?;
            return Ok(Ret::Value(Value::from(due)));
        }
        Ok(Ret::Value(Value::from(add(due_date, RelativeDelta::days(nb_days))?)))
    }
}

method! {
    /// `_check_valid_char_value(self)` (account_payment_term.py:323),
    /// `@api.constrains('days_next_month')`.
    pub async fn _check_valid_char_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let raw = record.get("days_next_month").await?;
            let text = raw.as_str().unwrap_or_default();
            // `record.days_next_month and
            //  record.days_next_month.removeprefix('-').isnumeric()`
            let digits = text.strip_prefix('-').unwrap_or(text);
            let numeric = raw.is_truthy()
                && !digits.is_empty()
                && digits.chars().all(|c| c.is_numeric());
            if numeric {
                let days: i64 = text
                    .parse()
                    .map_err(|_| OdooError::internal(format!("invalid literal for int() with base 10: {text:?}")))?;
                if !(0..=31).contains(&days) {
                    return Err(OdooError::validation("The days added must be between 0 and 31."));
                }
            } else {
                return Err(OdooError::validation(
                    "The days added must be a number and has to be between 0 and 31.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_days_next_month(self)` (account_payment_term.py:332),
    /// `@api.depends('delay_type')`.
    pub async fn _compute_display_days_next_month(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let delay_type = record.get("delay_type").await?;
            record
                .set(
                    "display_days_next_month",
                    Value::Bool(delay_type == v!("days_end_of_month_on_the")),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_percent(self)` (account_payment_term.py:337),
    /// `@api.constrains('value', 'value_amount')`.
    pub async fn _check_percent(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for term_line in recs.iter() {
            let value = term_line.get("value").await?;
            let value_amount = term_line
                .get("value_amount")
                .await?
                .to_f64()
                .ok_or_else(|| OdooError::internal("value_amount is not a float"))?;
            if value == v!("percent") && (value_amount < 0.0 || value_amount > 100.0) {
                return Err(OdooError::validation(
                    "Percentages on the Payment Terms lines must be between 0 and 100.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_days(self)` (account_payment_term.py:343),
    /// `@api.depends('payment_id')`.
    pub async fn _compute_days(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let nb_days = line
                .get("nb_days")
                .await?
                .to_i64()
                .ok_or_else(|| OdooError::internal("nb_days is not an int"))?;
            // Line.payment_id.line_ids[-1] is the new line that has been just
            // added when clicking "add a new line"
            if nb_days == 0 {
                let payment = line.recs("payment_id").await?;
                let line_ids = payment.recs("line_ids").await?;
                if line_ids.len() > 1 {
                    let previous = line_ids.browse(line_ids.ids()[line_ids.len() - 2].clone());
                    let previous_days = previous
                        .get("nb_days")
                        .await?
                        .to_i64()
                        .ok_or_else(|| OdooError::internal("nb_days is not an int"))?;
                    line.set("nb_days", v!(previous_days + 30)).await?;
                    continue;
                }
            }
            line.set("nb_days", v!(nb_days)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_value_amount(self)` (account_payment_term.py:352),
    /// `@api.depends('payment_id')`.
    pub async fn _compute_value_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let value = line.get("value").await?;
            if value == v!("fixed") {
                line.set("value_amount", v!(0)).await?;
                continue;
            }
            let payment = line.recs("payment_id").await?;
            let line_ids = payment.recs("line_ids").await?;
            let percent_lines = line_ids
                .filtered(|r| {
                    Box::pin(async move { Ok(r.get("value").await? == v!("percent")) })
                })
                .await?;
            let mut amount = 0.0;
            for percent_line in percent_lines.iter() {
                amount += percent_line
                    .get("value_amount")
                    .await?
                    .to_f64()
                    .ok_or_else(|| OdooError::internal("value_amount is not a float"))?;
            }
            line.set("value_amount", Value::from(100.0 - amount)).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests (the due-date computation is pure logic once the line fields are in
// the cache; the fixtures below use a null-cursor environment).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::into_value;
    use chrono::NaiveDate;
    use std::collections::HashMap;
    use std::sync::Arc as StdArc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::SelectionSpec as TestSelectionSpec;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    /// A field of ``model`` with the attributes the registry composition
    /// computes ([`FieldDef::setup_attrs`]).
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// An `ir.default` model whose `_get_model_defaults` returns an empty dict
    /// (the base addon is not ported; the defaults then come from the context
    /// and the field defaults only).
    fn register_empty_ir_default(registry: &mut Registry) {
        odoo_orm::method! {
            async fn _get_model_defaults(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                Ok(Ret::Value(Value::Object(Object::new())))
            }
        }
        let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
        ir_default.methods.insert(
            "_get_model_defaults".to_string(),
            StdArc::new(MethodChain::from_methods(vec![Method::new("_get_model_defaults", _get_model_defaults)])),
        );
        registry.set_model("ir.default", StdArc::new(ir_default));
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

    /// A `account.payment.term.line` class with this unit's methods and the
    /// fields `_get_due_date` reads, in a null-cursor environment.
    fn line_recs() -> Records {
        let mut registry = Registry::init("account_payment_term_line", Vec::new());
        let mut class = ModelClass::new("account.payment.term.line", ModelMeta::new("account.payment.term.line"));
        class.fields.insert("id".into(), defined("account.payment.term.line", FieldDef::id()));
        class.fields.insert(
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
        class.fields.insert(
            "value_amount".into(),
            defined("account.payment.term.line", FieldDef::float("value_amount")),
        );
        class.fields.insert(
            "delay_type".into(),
            defined(
                "account.payment.term.line",
                FieldDef::selection(
                    "delay_type",
                    TestSelectionSpec::Static(vec![
                        ("days_after".into(), "Days after invoice date".into()),
                        ("days_after_end_of_month".into(), "Days after end of month".into()),
                        ("days_after_end_of_next_month".into(), "Days after end of next month".into()),
                        ("days_end_of_month_on_the".into(), "Days end of month on the".into()),
                    ]),
                ),
            ),
        );
        class.fields.insert(
            "days_next_month".into(),
            defined("account.payment.term.line", FieldDef::char("days_next_month")),
        );
        class.fields.insert(
            "nb_days".into(),
            defined("account.payment.term.line", FieldDef::integer("nb_days")),
        );
        class.fields.insert(
            "display_days_next_month".into(),
            defined("account.payment.term.line", FieldDef::boolean("display_days_next_month")),
        );
        class.fields.insert(
            "payment_id".into(),
            defined(
                "account.payment.term.line",
                FieldDef::many2one("payment_id", "account.payment.term"),
            ),
        );
        // the log-access columns the access checks fill the cache of
        for fname in ["create_uid", "write_uid"] {
            class.fields.insert(
                fname.into(),
                defined("account.payment.term.line", FieldDef::many2one(fname, "res.users")),
            );
        }
        for fname in ["create_date", "write_date"] {
            class.fields.insert(fname.into(), defined("account.payment.term.line", FieldDef::datetime(fname)));
        }
        // the unit's methods (most-derived) plus the base method chains, like
        // the registry composition does
        let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
        for method in AccountPaymentTermLine.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, StdArc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("account.payment.term.line", StdArc::new(class));
        // the comodel of `payment_id`, for `_compute_days` / `_compute_value_amount`
        let mut term = ModelClass::new("account.payment.term", ModelMeta::new("account.payment.term"));
        term.fields.insert("id".into(), defined("account.payment.term", FieldDef::id()));
        term.fields.insert(
            "line_ids".into(),
            defined(
                "account.payment.term",
                FieldDef::one2many("line_ids", "account.payment.term.line", "payment_id"),
            ),
        );
        registry.set_model("account.payment.term", StdArc::new(term));
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), defined("res.users", FieldDef::id()));
        registry.set_model("res.users", StdArc::new(users));
        register_empty_ir_default(&mut registry);
        let env = Environment::null_cursor(StdArc::new(registry));
        env.model("account.payment.term.line")
    }

    /// A line with the given delay fields in the cache.
    fn line_with(delay_type: &str, nb_days: i64, days_next_month: Value) -> Records {
        let recs = line_recs();
        let line = recs.browse(Id::Db(1));
        block_on(async {
            line.update_cache(
                vals! {
                    "delay_type": delay_type,
                    "nb_days": nb_days,
                    "days_next_month": days_next_month,
                },
                false,
            )
            .await
            .unwrap();
        });
        line
    }

    fn date(y: i32, m: u32, d: u32) -> Value {
        Value::from(NaiveDate::from_ymd_opt(y, m, d).unwrap())
    }

    fn due_date_of(line: &Records, date_ref: Value) -> Value {
        block_on(async {
            into_value(line.call("_get_due_date", &[date_ref], &Object::new()).await.unwrap())
        })
    }

    #[test]
    fn test_get_due_date_days_after() {
        // account_payment_term.py:320: `due_date + relativedelta(days=self.nb_days)`
        let line = line_with("days_after", 30, v!("10"));
        assert_eq!(due_date_of(&line, date(2024, 1, 15)), date(2024, 2, 14));
        // zero days keeps the reference date
        let line = line_with("days_after", 0, v!("10"));
        assert_eq!(due_date_of(&line, date(2024, 1, 15)), date(2024, 1, 15));
    }

    #[test]
    fn test_get_due_date_days_after_end_of_month() {
        // account_payment_term.py:307: `end_of(due_date, 'month') + relativedelta(days=self.nb_days)`
        let line = line_with("days_after_end_of_month", 5, v!("10"));
        assert_eq!(due_date_of(&line, date(2024, 1, 15)), date(2024, 2, 5));
        // the month end is the reference, not the date itself
        let line = line_with("days_after_end_of_month", 0, v!("10"));
        assert_eq!(due_date_of(&line, date(2024, 1, 15)), date(2024, 1, 31));
    }

    #[test]
    fn test_get_due_date_days_after_end_of_next_month() {
        // account_payment_term.py:309: 2024 is a leap year
        let line = line_with("days_after_end_of_next_month", 10, v!("10"));
        assert_eq!(due_date_of(&line, date(2024, 1, 15)), date(2024, 3, 10));
        let line = line_with("days_after_end_of_next_month", 0, v!("10"));
        assert_eq!(due_date_of(&line, date(2024, 1, 15)), date(2024, 2, 29));
    }

    #[test]
    fn test_get_due_date_days_end_of_month_on_the() {
        // account_payment_term.py:319: `+ relativedelta(months=1, day=days_next_month)`
        let line = line_with("days_end_of_month_on_the", 30, v!("10"));
        assert_eq!(due_date_of(&line, date(2024, 1, 5)), date(2024, 3, 10));
        // `days_next_month <= 0`: `end_of(due_date + relativedelta(days=self.nb_days), 'month')`
        let line = line_with("days_end_of_month_on_the", 30, v!("0"));
        assert_eq!(due_date_of(&line, date(2024, 1, 15)), date(2024, 2, 29));
        // `int(False)` is 0 in Python
        let line = line_with("days_end_of_month_on_the", 30, Value::Bool(false));
        assert_eq!(due_date_of(&line, date(2024, 1, 15)), date(2024, 2, 29));
        // `except ValueError: days_next_month = 1`
        let line = line_with("days_end_of_month_on_the", 30, v!("abc"));
        assert_eq!(due_date_of(&line, date(2024, 1, 5)), date(2024, 3, 1));
    }

    #[test]
    fn test_check_valid_char_value() {
        // account_payment_term.py:323-329
        let cases: Vec<(Value, bool, &str)> = vec![
            (v!("10"), true, ""),
            (v!("0"), true, ""),
            (v!("31"), true, ""),
            (v!("-5"), false, "between 0 and 31"),
            (v!("32"), false, "between 0 and 31"),
            (v!("abc"), false, "must be a number"),
            (Value::Bool(false), false, "must be a number"),
        ];
        for (days_next_month, valid, message) in cases {
            let recs = line_recs();
            let line = recs.browse(Id::Db(1));
            block_on(async {
                line.update_cache(vals! {"days_next_month": days_next_month.clone()}, false).await.unwrap();
            });
            let error = block_on(async { line.call("_check_valid_char_value", &[], &Object::new()).await });
            if valid {
                assert!(error.is_ok(), "expected {days_next_month:?} to be valid: {:?}", error.err());
            } else {
                let error = error.unwrap_err();
                assert!(error.to_string().contains(message), "{days_next_month:?}: {error}");
            }
        }
    }

    #[test]
    fn test_check_percent() {
        // account_payment_term.py:337-340
        for (value, amount, valid) in
            [("percent", 100.0, true), ("percent", -1.0, false), ("percent", 100.5, false), ("fixed", 250.0, true)]
        {
            let recs = line_recs();
            let line = recs.browse(Id::Db(1));
            block_on(async {
                line.update_cache(vals! {"value": value, "value_amount": amount}, false).await.unwrap();
            });
            let error = block_on(async { line.call("_check_percent", &[], &Object::new()).await });
            assert_eq!(error.is_ok(), valid, "{value} {amount}");
        }
    }

    #[test]
    fn test_compute_days_and_value_amount() {
        // account_payment_term.py:343-360: a new line inherits the delay of
        // the previous line (+30) and the remaining percentage
        block_on(async {
            let recs = line_recs();
            // a payment term with two lines: 30% then the balance (both percent)
            let term = recs.env().model("account.payment.term").browse(Id::Db(1));
            let line1 = recs.browse(Id::Db(1));
            line1.update_cache(
                vals! {
                    "value": "percent",
                    "value_amount": 30.0,
                    "delay_type": "days_after",
                    "nb_days": 30,
                    "payment_id": v!(1),
                },
                false,
            )
            .await
            .unwrap();
            let line2 = recs.browse(Id::Db(2));
            line2.update_cache(
                vals! {"value": "percent", "value_amount": 0.0, "nb_days": 0, "payment_id": v!(1)},
                false,
            )
            .await
            .unwrap();
            term.update_cache(vals! {"line_ids": v!([1, 2])}, false).await.unwrap();

            line2.call("_compute_days", &[], &Object::new()).await.unwrap();
            assert_eq!(line2.get("nb_days").await.unwrap(), v!(60)); // 30 + 30
            line2.call("_compute_value_amount", &[], &Object::new()).await.unwrap();
            assert_eq!(line2.get("value_amount").await.unwrap(), Value::from(70.0)); // 100 - 30

            // a fixed line computes 0
            let line3 = recs.browse(Id::Db(3));
            line3.update_cache(
                vals! {"value": "fixed", "value_amount": 50.0, "nb_days": 15, "payment_id": v!(1)},
                false,
            )
            .await
            .unwrap();
            line3.call("_compute_value_amount", &[], &Object::new()).await.unwrap();
            assert_eq!(line3.get("value_amount").await.unwrap(), Value::from(0.0));

            // display_days_next_month follows the delay type
            line1.call("_compute_display_days_next_month", &[], &Object::new()).await.unwrap();
            assert_eq!(line1.get("display_days_next_month").await.unwrap(), Value::Bool(false));
            line3.update_cache(vals! {"delay_type": "days_end_of_month_on_the"}, false).await.unwrap();
            line3.call("_compute_display_days_next_month", &[], &Object::new()).await.unwrap();
            assert_eq!(line3.get("display_days_next_month").await.unwrap(), Value::Bool(true));
        });
    }

    #[test]
    fn test_meta_describes_the_python_class() {
        let line = AccountPaymentTermLine;
        assert_eq!(line.module(), "account");
        let meta = line.meta();
        assert_eq!(meta.name.as_deref(), Some("account.payment.term.line"));
        assert_eq!(meta.description.as_deref(), Some("Payment Terms Line"));
        assert_eq!(meta.order.as_deref(), Some("id"));
        let fields = line.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "value", "value_amount", "delay_type", "display_days_next_month", "days_next_month",
                "nb_days", "payment_id",
            ]
        );
        let flags_of = |name: &str| {
            line.methods().iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        assert_eq!(flags_of("_check_valid_char_value").constrains, vec!["days_next_month"]);
        assert_eq!(flags_of("_check_percent").constrains, vec!["value", "value_amount"]);
        assert_eq!(flags_of("_compute_days").depends, vec!["payment_id"]);
        assert_eq!(flags_of("_compute_value_amount").depends, vec!["payment_id"]);
    }
}
