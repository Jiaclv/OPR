//! Port of `odoo/addons/account/models/account_account.py` lines 749-1001:
//! the opening debit/credit inverses of `AccountAccount` and the
//! `import_account_opening_balance` precommit hook (unit
//! account-mdl-account_account).

use odoo::prelude::*;
use odoo_orm::method::Params;
use odoo_orm::prelude::*;

/// The key of the precommit data holding the opening balances
/// (Python: `cr.precommit.data['import_account_opening_balance']`).
///
/// Deviation: the port's `odoo::sql_db::Callbacks` carries no `data` dict, so
/// the opening balances are kept in the request-scoped `cr.cache` under this
/// key (see the status file — after a rollback the Python data is cleared
/// while the port's cache entry would survive).
const OPENING_BALANCE_DATA_KEY: &str = "import_account_opening_balance";

// ---------------------------------------------------------------------------
// The field inverses (account_account.py:749-778).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_set_opening_debit(self)` (account_account.py:749).
    pub async fn _set_opening_debit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let amount = record.get("opening_debit").await?;
            recs.call("_set_opening_debit_credit", &[amount, v!("debit")], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_set_opening_credit(self)` (account_account.py:753).
    pub async fn _set_opening_credit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let amount = record.get("opening_credit").await?;
            recs.call("_set_opening_debit_credit", &[amount, v!("credit")], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_set_opening_balance(self)` (account_account.py:757): tracking of the
    /// balances to be used after the import to populate the opening move in
    /// batch.
    pub async fn _set_opening_balance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for account in recs.iter() {
            let balance = account.get("opening_balance").await?;
            let balance = balance.to_f64().unwrap_or(0.0);
            // Python: abs(balance) if balance > 0.0 else 0.0 / abs(balance) if balance < 0.0 else 0.0
            let debit = if balance > 0.0 { balance.abs() } else { 0.0 };
            let credit = if balance < 0.0 { balance.abs() } else { 0.0 };
            account.call("_set_opening_debit_credit", &[v!(debit), v!("debit")], &Object::new()).await?;
            account.call("_set_opening_debit_credit", &[v!(credit), v!("credit")], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_set_opening_debit_credit(self, amount, field)` (account_account.py:764):
    /// generic function called by both opening_debit and opening_credit's
    /// inverse function. 'Amount' parameter is the value to be set, and field
    /// either 'debit' or 'credit', depending on which one of these two fields
    /// got assigned.
    pub async fn _set_opening_debit_credit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let amount: Value = p.get("amount", Value::Null)?;
        let field: String = p.get("field", String::new())?;
        p.done()?;
        recs.ensure_one()?;
        let cr = recs.env().cr();
        // Python: the data lives in `cr.precommit.data`; the port keeps it in
        // the request-scoped `cr.cache` (see the module docs).
        let registered = {
            let mut cache = cr.cache.lock().unwrap_or_else(|e| e.into_inner());
            if !cache.contains_key(OPENING_BALANCE_DATA_KEY) {
                cache.insert(OPENING_BALANCE_DATA_KEY.to_string(), Value::object());
                true
            } else {
                false
            }
        };
        if registered {
            // Python: self.env.cr.precommit.add(self._load_precommit_update_opening_move)
            let callback_recs = recs.clone();
            cr.precommit.add(move || {
                Box::pin(async move {
                    callback_recs
                        .call("_load_precommit_update_opening_move", &[], &Object::new())
                        .await
                        .map(|_| ())
                })
            });
        }
        let company = recs.env().company().await?;
        let company_id = company.id()?.as_i64().unwrap_or_default();
        let record_id = recs.id()?.as_i64().unwrap_or_default();
        let index = if field == "debit" { 0 } else { 1 };
        {
            let mut cache = cr.cache.lock().unwrap_or_else(|e| e.into_inner());
            let data = cache
                .get_mut(OPENING_BALANCE_DATA_KEY)
                .and_then(Value::as_object_mut)
                .ok_or_else(|| OdooError::internal("the opening-balance precommit data is missing"))?;
            // Python: data.setdefault(self.env.company.id, {}).setdefault(self.id, [None, None])
            let company_entry = data.entry(company_id.to_string()).or_insert_with(Value::object);
            let company_obj = company_entry
                .as_object_mut()
                .ok_or_else(|| OdooError::internal("the opening-balance precommit data is not an object"))?;
            let slot = company_obj
                .entry(record_id.to_string())
                .or_insert_with(|| v!([null, null]));
            let slot_items = slot
                .as_array_mut()
                .ok_or_else(|| OdooError::internal("the opening-balance precommit slot is not a list"))?;
            slot_items[index] = amount;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_load_precommit_update_opening_move` (account_account.py:984).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_load_precommit_update_opening_move(self)` (account_account.py:985):
    /// precommit callback to recompute the opening move according the opening
    /// balances that changed. This is particularly useful when importing a
    /// csv containing the 'opening_balance' column. In that case, we don't
    /// want to use the inverse method set on field since it will be called
    /// for each account separately. That would be quite costly in terms of
    /// performances. Instead, the opening balances are collected and this
    /// method is called once at the end to update the opening move
    /// accordingly.
    pub async fn _load_precommit_update_opening_move(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let cr = recs.env().cr();
        // Python: data = self.env.cr.precommit.data.pop('import_account_opening_balance', {})
        let data = {
            let mut cache = cr.cache.lock().unwrap_or_else(|e| e.into_inner());
            cache.remove(OPENING_BALANCE_DATA_KEY).unwrap_or_else(Value::object)
        };

        let empty = Object::new();
        for (company_id, account_values) in data.as_object().unwrap_or(&empty) {
            let company_id = company_id.parse::<i64>().unwrap_or_default();
            // Python: self.env['res.company'].browse(company_id)._update_opening_move(
            //     {self.env['account.account'].browse(account_id): values
            //      for account_id, values in account_values.items()})
            // The dict keyed by recordsets travels as an object of account
            // ids (contract §13).
            recs
                .model("res.company")
                .browse(vec![Id::Db(company_id)])
                .call("_update_opening_move", &[account_values.clone()], &Object::new())
                .await?;
        }

        recs.env().flush_all().await?;
        Ok(Ret::None)
    }
}
