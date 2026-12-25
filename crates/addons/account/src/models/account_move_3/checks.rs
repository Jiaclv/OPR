//! The balanced-entry check and the constraint methods of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 2968-3076).

use std::future::Future;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{SQL, SqlArg};

use super::helpers::{
    BYPASS_LOCK_CHECK, call_value, ids_of_value, is_invoice, is_purchase_document, is_sale_document,
};
use crate::models::account_move_4::{SyncContainer, container_records};

method! {
    /// `_check_balanced(self, container)` (account_move.py:2969): a
    /// `@contextmanager` asserting the move is fully balanced debit = credit
    /// around the body (`create`/`write`, unit account-mdl-account_move_2).
    /// An error is raised if it's not the case.
    ///
    /// The guarded body cannot cross the dynamic-call boundary (contract
    /// §13); the logic is [`check_balanced_impl`], which takes the body as a
    /// future — the in-crate callers (`create`/`write`, unit
    /// account-mdl-account_move_4) call it directly.
    pub async fn _check_balanced(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _container = p.get("container", Value::Null)?;
        p.done()?;
        todo!(
            "TODO(port): account_move.py:2969 the @contextmanager body cannot travel \
             through a dynamic call (contract §13); use check_balanced_impl(.., body)"
        );
    }
}

/// The body of `_check_balanced` (account_move.py:2969): run ``body`` inside
/// the `_disable_recursion(container, 'check_move_validity', default=True,
/// target=False)` guard, then raise on the unbalanced moves — unless the
/// recursion was disabled, in which case the check is skipped (`if disabled:
/// return`).
pub(crate) async fn check_balanced_impl<T, F>(
    recs: &Records,
    container: &SyncContainer,
    body: F,
) -> OdooResult<T>
where
    F: Future<Output = OdooResult<T>>,
{
    // `with self._disable_recursion(container, 'check_move_validity', default=True,
    //                               target=False) as disabled:`
    // The `container` argument of `_disable_recursion` is deprecated and
    // unused; the port passes a null value.
    let (result, disabled): (T, bool) =
        crate::models::account_move_7::tooling::disable_recursion(
            recs,
            &Value::Null,
            "check_move_validity",
            v!(true),
            v!(false),
            |disabled| async move {
                let result = body.await?;
                Ok((result, disabled))
            },
        )
        .await?;
    // `if disabled: return`
    if disabled {
        return Ok(result);
    }
    // `if unbalanced_moves := self._get_unbalanced_moves(container):`
    let unbalanced_moves = get_unbalanced_moves_of(recs, &container_records(container)).await?;
    if unbalanced_moves.is_truthy() {
        let rows = unbalanced_moves.as_slice().ok_or_else(|| {
            OdooError::internal("_get_unbalanced_moves must return a list of rows")
        })?;
        if rows.len() == 1 {
            return Err(OdooError::user("The entry is not balanced."));
        }
        let mut error_msg = String::from("The following entries are unbalanced:\n\n");
        for row in rows {
            // `error_msg += f"  - {self.browse(move[0]).name}\n"`
            let move_id = row
                .idx(0)
                .ok_or_else(|| OdooError::internal("an unbalanced-moves row must carry the move id"))?;
            let name = recs.browse(ids_of_value(move_id)).get("name").await?;
            error_msg.push_str(&format!("  - {name}\n"));
        }
        return Err(OdooError::user(error_msg));
    }
    Ok(result)
}

method! {
    /// `_get_unbalanced_moves(self, container)` (account_move.py:2988).
    ///
    /// /!\ As this method is called in create / write, we can't make the
    /// assumption the computed stored fields are already done. Then, this
    /// query MUST NOT depend on computed stored fields.
    /// It happens as the ORM calls create() with the 'no_recompute' statement.
    ///
    /// The port's ``container['records']`` carries the ids of the records (a
    /// recordset cannot travel through a dynamic call, contract §14); the ids
    /// are browsed back on the caller's model.
    pub async fn _get_unbalanced_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let container = p.get("container", Value::Null)?;
        p.done()?;
        let records_value = container
            .as_object()
            .and_then(|container| container.get("records"))
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: container['records']"))?;
        let all_records = recs.model(recs.model_name()).browse(ids_of_value(&records_value));
        Ok(Ret::Value(get_unbalanced_moves_of(recs, &all_records).await?))
    }
}

/// The query of `_get_unbalanced_moves` (account_move.py:2988) over the given
/// records — the shared body of the registered method and of
/// [`check_balanced_impl`]. An empty result is the falsy empty list where
/// Python returns `None`.
async fn get_unbalanced_moves_of(recs: &Records, all_records: &Records) -> OdooResult<Value> {
    let moves = all_records
        .filtered(|mv| Box::pin(async move { Ok(!mv.recs("line_ids").await?.is_empty()) }))
        .await?;
    if moves.is_empty() {
        return Ok(Value::Array(Vec::new()));
    }

    recs.model("account.move.line").flush_model(Some(&["debit", "credit", "balance", "currency_id", "move_id"])).await?;
    // `tuple(moves.ids)` — the stored ids (a record under construction
    // contributes its origin id, like Python's `OriginIds`)
    let ids = Value::Tuple(
        moves.origin_ids().iter().filter_map(Id::as_i64).map(Value::Int).collect(),
    );
    let query = SQL::format(
        r#"
        SELECT line.move_id,
               ROUND(SUM(line.debit), currency.decimal_places) debit,
               ROUND(SUM(line.credit), currency.decimal_places) credit
          FROM account_move_line line
          JOIN account_move move ON move.id = line.move_id
          JOIN res_company company ON company.id = move.company_id
          JOIN res_currency currency ON currency.id = company.currency_id
         WHERE line.move_id IN %s
      GROUP BY line.move_id, currency.decimal_places
        HAVING ROUND(SUM(line.balance), currency.decimal_places) != 0
        "#,
        [SqlArg::Value(ids)],
    )?;
    let rows = recs.env().execute_query(&query).await?;
    Ok(Value::from_vec(
        rows.into_iter().map(|row| Value::Tuple(row)).collect::<Vec<_>>(),
    ))
}

method! {
    /// `_check_fiscal_lock_dates(self)` (account_move.py:3010).
    pub async fn _check_fiscal_lock_dates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // `self.env.context.get('bypass_lock_check') is BYPASS_LOCK_CHECK` —
        // identity in Python, the marker-value equality of the port here
        if recs
            .env()
            .context()
            .get("bypass_lock_check")
            .map(|value| value == &BYPASS_LOCK_CHECK())
            .unwrap_or(false)
        {
            return Ok(Ret::None);
        }
        for mv in recs.iter() {
            let journal = mv.recs("journal_id").await?;
            let journal_type = if journal.is_empty() {
                String::new()
            } else {
                journal.get("type").await?.to_string()
            };
            // `sale=journal and journal.type == 'sale'` — truthy only when the
            // journal exists and matches
            let violated_lock_dates = call_value(
                mv.recs("company_id")
                    .await?
                    .call(
                        "_get_lock_date_violations",
                        &[mv.get("date").await?],
                        &vals! {
                            "fiscalyear": true,
                            "sale": !journal.is_empty() && journal_type == "sale",
                            "purchase": !journal.is_empty() && journal_type == "purchase",
                            "tax": false,
                            "hard": true,
                        },
                    )
                    .await?,
            );
            if violated_lock_dates.is_truthy() {
                let lock_date_info = call_value(
                    recs.model("res.company")
                        .call("_format_lock_dates", &[violated_lock_dates], &Object::new())
                        .await?,
                )
                .to_string();
                return Err(OdooError::user(format!(
                    "You cannot add/modify entries prior to and inclusive of: {lock_date_info}."
                )));
            }
        }
        Ok(Ret::Value(Value::Bool(true)))
    }
}

method! {
    /// `_require_bill_date_for_autopost(self)` (account_move.py:3030),
    /// `@api.constrains('auto_post', 'invoice_date')`: vendor bills must have
    /// an invoice date set to be posted. Require it for auto-posted bills.
    pub async fn _require_bill_date_for_autopost(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let auto_post = record.get("auto_post").await?.to_string();
            let invoice_date = record.get("invoice_date").await?;
            if auto_post != "no" && is_purchase_document(&record, false).await? && !invoice_date.is_truthy() {
                return Err(OdooError::validation(
                    "For this entry to be automatically posted, it required a bill date.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_journal_move_type(self)` (account_move.py:3037),
    /// `@api.constrains('journal_id', 'move_type')`.
    pub async fn _check_journal_move_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let journal_type = mv.recs("journal_id").await?.get("type").await?.to_string();
            if is_purchase_document(&mv, true).await? && journal_type != "purchase" {
                return Err(OdooError::validation(
                    "Cannot create a purchase document in a non purchase journal",
                ));
            }
            if is_sale_document(&mv, true).await? && journal_type != "sale" {
                return Err(OdooError::validation(
                    "Cannot create a sale document in a non sale journal",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_validate_taxes_country(self)` (account_move.py:3045),
    /// `@api.constrains('line_ids', 'fiscal_position_id', 'company_id')`: by
    /// playing with the fiscal position in the form view, it is possible to
    /// keep taxes on the invoices from a different country than the one
    /// allowed by the fiscal country or the fiscal position. This contrains
    /// ensure such account.move cannot be kept, as they could generate
    /// inconsistencies in the reports.
    pub async fn _validate_taxes_country(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // We need to ensure this field has been computed, as we use it in our check
        recs.call("_compute_tax_country_id", &[], &Object::new()).await?;
        for record in recs.iter() {
            let amls = record.recs("line_ids").await?;
            // `amls.tax_ids.country_id | amls.tax_line_id.country_id`
            let tax_countries = amls.recs("tax_ids").await?.recs("country_id").await?;
            let impacted_countries = tax_countries
                .union_one(&amls.recs("tax_line_id").await?.recs("country_id").await?)?;
            if !impacted_countries.is_empty() && impacted_countries != record.recs("tax_country_id").await? {
                let fiscal_position = record.recs("fiscal_position_id").await?;
                if !fiscal_position.is_empty() && impacted_countries != fiscal_position.recs("country_id").await? {
                    return Err(OdooError::validation(
                        "This entry contains taxes that are not compatible with your fiscal position. Check the country set in fiscal position and in your tax configuration.",
                    ));
                }
                return Err(OdooError::validation(
                    "This entry contains one or more taxes that are incompatible with your fiscal country. Check company fiscal country in the settings and tax country in taxes configuration.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_invoice_currency_rate(self)` (account_move.py:3060),
    /// `@api.constrains('invoice_currency_rate')`: ensure the currency rate is
    /// strictly positive when invoice currency differs from company currency.
    pub async fn _check_invoice_currency_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let currency = mv.recs("currency_id").await?;
            let company = mv.recs("company_id").await?;
            let invoice_currency_rate = mv.get("invoice_currency_rate").await?.to_f64().unwrap_or(0.0);
            if !currency.is_empty()
                && !company.is_empty()
                && currency != company.recs("currency_id").await?
                && is_invoice(&mv, true).await?
                && invoice_currency_rate <= 0.0
            {
                return Err(OdooError::validation("The currency rate must be strictly positive."));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_statement_journal(self)` (account_move.py:3073),
    /// `@api.constrains('journal_id')`.
    pub async fn _check_statement_journal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let has_statement = !mv.recs("statement_id").await?.is_empty();
            let journal_type = mv.recs("journal_id").await?.get("type").await?.to_string();
            let in_journal_types = journal_type == "bank" || journal_type == "cash" || journal_type == "credit";
            if has_statement && !in_journal_types {
                return Err(OdooError::validation(
                    "Bank statements must be linked to a journal of type Bank, Cash or Credit.",
                ));
            }
        }
        Ok(Ret::None)
    }
}
