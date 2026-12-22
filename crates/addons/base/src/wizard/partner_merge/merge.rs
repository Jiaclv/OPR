//! The merge itself of `odoo/addons/base/wizard/base_partner_merge.py`
//! (lines 360-522): `_get_summable_fields`, `_merge_values`, `_update_values`,
//! `_merge_bank_accounts`, `_merge` and `_log_merge_operation`.

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::fields::FieldType;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{command_link, id_value, ids_value, ret_object, ret_records, ret_value};

/// `_logger = logging.getLogger('odoo.addons.base.partner.merge')`.
macro_rules! merge_log {
    ($level:ident, $($arg:tt)*) => {
        log::$level!(target: "odoo.addons.base.partner.merge", $($arg)*)
    };
}

/// Python `a + b` for the numbers the summable fields hold (`int + int` keeps
/// an int, any `float` gives a float; anything else raises like Python).
fn value_add(a: &Value, b: &Value) -> OdooResult<Value> {
    let both_int = matches!(a, Value::Int(_) | Value::Bool(_)) && matches!(b, Value::Int(_) | Value::Bool(_));
    if both_int {
        Ok(Value::Int(a.to_i64().unwrap_or(0) + b.to_i64().unwrap_or(0)))
    } else if let (Some(x), Some(y)) = (a.to_f64(), b.to_f64()) {
        Ok(Value::Float(x + y))
    } else {
        Err(OdooError::internal(format!("unsupported operand type(s) for +: {a:?} and {b:?}")))
    }
}

/// Python `sum(values)`: the sum of a sequence of numbers, starting at `0`.
fn sum_values(values: &[Value]) -> OdooResult<Value> {
    let mut total = Value::Int(0);
    for value in values {
        total = value_add(&total, value)?;
    }
    Ok(total)
}

method! {
    /// `_get_summable_fields(self)` (base_partner_merge.py:360): returns the
    /// list of fields that should be summed when merging partners.
    pub async fn _get_summable_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_merge_values(self, src_partners, dst_partner)` (base_partner_merge.py:366):
    /// get values for the dst_partner using values from the src_partners.
    ///
    /// :param src_partners : recordset of source res.partner
    /// :param dst_partner : record of destination res.partner
    ///
    /// ``src_partners`` / ``dst_partner`` are recordsets in Python; the
    /// registered form takes the ids. The Python result keys
    /// ``values_by_company`` by company *records*; the port keys it by company
    /// id (`Records` cannot be a `Value` key -- see the status file).
    pub async fn _merge_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let src_ids: Vec<i64> = p.opt("src_partners")?
            .ok_or_else(|| OdooError::internal("_merge_values() missing 1 required positional argument: 'src_partners'"))?;
        let dst_id: i64 = p.opt("dst_partner")?
            .ok_or_else(|| OdooError::internal("_merge_values() missing 1 required positional argument: 'dst_partner'"))?;
        p.done()?;
        let partner = recs.env().model("res.partner");
        let src_partners = partner.browse(src_ids);
        let dst_partner = partner.browse(vec![Id::Db(dst_id)]);

        // model_fields = dst_partner.fields_get().keys()
        let model_fields = ret_object(dst_partner.call("fields_get", &[], &Object::new()).await?, "fields_get")?;
        // summable_fields = self._get_summable_fields()
        let summable_value = ret_value(recs.call("_get_summable_fields", &[], &Object::new()).await?, "_get_summable_fields")?;
        let summable_fields: Vec<&str> =
            summable_value.as_slice().unwrap_or_default().iter().filter_map(Value::as_str).collect();

        let mut values = Object::new();
        let mut values_by_company: Vec<(i64, Object)> = Vec::new(); // {company: vals}, in insertion order
        for column in model_fields.keys() {
            let Some(field) = dst_partner.class().field(column) else { continue };
            if !field.copy.unwrap_or(true) {
                continue;
            }
            let is_x2many = matches!(field.ty, FieldType::Many2many | FieldType::One2many);
            if !is_x2many && field.compute.is_none() {
                // Python: `for item in itertools.chain(src_partners, [dst_partner]):`
                for item in src_partners.iter().chain(std::iter::once(dst_partner.clone())) {
                    let item_value = item.get(column).await?;
                    if !item_value.is_truthy() {
                        continue;
                    }
                    if field.ty == FieldType::Reference {
                        values.insert(column.clone(), item_value);
                    } else if summable_fields.iter().any(|f| *f == column) && values.get(column).is_some_and(Value::is_truthy) {
                        // Python: `values[column] += write_serializer(item[column])`
                        let current = values.get(column).cloned().unwrap_or(Value::Null);
                        values.insert(column.clone(), value_add(&current, &item_value)?);
                    } else {
                        // Python: `values[column] = write_serializer(item[column])` --
                        // `write_serializer(item)` takes `item.id` for a BaseModel
                        // instance; the port's relational field reads already yield
                        // the ids (contract §6), so the value is kept as is
                        values.insert(column.clone(), item_value);
                    }
                }
            } else if field.company_dependent && summable_fields.iter().any(|f| *f == column) {
                // sum the values of partners for each company; use sudo() to
                // compute the sum on all companies, including forbidden ones
                let partners = src_partners.concat_one(&dst_partner)?.sudo(true);
                let companies = recs.env().model("res.company").sudo(true).search(&v!([]), 0, None, None).await?;
                for company in companies.iter() {
                    let company_id = company.id()?.as_i64().unwrap_or_default();
                    let summed = sum_values(&partners.with_company(&company).await?.mapped(column).await?)?;
                    // Python: `values_by_company[company][column] = sum(...)`
                    let entry = values_by_company.iter_mut().find(|(key, _)| *key == company_id);
                    let company_vals = match entry {
                        Some((_, company_vals)) => company_vals,
                        None => {
                            values_by_company.push((company_id, Object::new()));
                            &mut values_by_company.last_mut().expect("pushed above").1
                        }
                    };
                    company_vals.insert(column.clone(), summed);
                }
            }
        }

        // remove fields that can not be updated (id and parent_id)
        values.shift_remove("id");
        let parent_id = values.shift_remove("parent_id");

        // Python returns {"values": values, "values_by_company": values_by_company,
        // "parent_id": parent_id}; ``values_by_company`` is keyed by the company
        // id here (a recordset cannot be a `Value` key)
        let mut values_by_company_value = Object::new();
        for (company_id, company_vals) in values_by_company {
            values_by_company_value.insert(company_id.to_string(), Value::Object(company_vals));
        }
        Ok(Ret::Value(v!({
            "values": Value::Object(values),
            "values_by_company": Value::Object(values_by_company_value),
            "parent_id": parent_id.unwrap_or(null),
        })))
    }
}

method! {
    /// `_update_values(self, src_partners, dst_partner)` (base_partner_merge.py:415):
    /// update values of dst_partner with the ones from the src_partners.
    ///
    /// :param src_partners : recordset of source res.partner
    /// :param dst_partner : record of destination res.partner
    pub async fn _update_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let src_ids: Vec<i64> = p.opt("src_partners")?
            .ok_or_else(|| OdooError::internal("_update_values() missing 1 required positional argument: 'src_partners'"))?;
        let dst_id: i64 = p.opt("dst_partner")?
            .ok_or_else(|| OdooError::internal("_update_values() missing 1 required positional argument: 'dst_partner'"))?;
        p.done()?;
        let partner = recs.env().model("res.partner");
        let dst_partner = partner.browse(vec![Id::Db(dst_id)]);
        let src_partners = partner.browse(src_ids.clone());

        merge_log!(debug, "_update_values for dst_partner: {dst_id} for src_partners: {}", Value::from_vec(src_ids));

        let merge_values = ret_object(
            recs.call("_merge_values", &[ids_value(&src_partners)?, id_value(&dst_partner)?], &Object::new()).await?,
            "_merge_values",
        )?;
        let values = merge_values
            .get("values")
            .and_then(Value::as_object)
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'values'"))?;
        let values_by_company = merge_values
            .get("values_by_company")
            .and_then(Value::as_object)
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'values_by_company'"))?;
        let parent_id = merge_values.get("parent_id").cloned().unwrap_or(Value::Null);

        dst_partner.call("write", &[Value::Object(values)], &Object::new()).await?;
        // Python: `for company, vals in values_by_company.items():
        // dst_partner.with_company(company).sudo().write(vals)` -- the keys are
        // company ids here (see `_merge_values`)
        for (company_id, vals) in &values_by_company {
            let company_db_id: i64 = company_id
                .parse()
                .map_err(|_| OdooError::internal(format!("invalid company id {company_id:?} in values_by_company")))?;
            let company_vals = vals.as_object().cloned().unwrap_or_default();
            let company = recs.env().model("res.company").browse(vec![Id::Db(company_db_id)]);
            dst_partner
                .with_company(&company)
                .await?
                .sudo(true)
                .call("write", &[Value::Object(company_vals)], &Object::new())
                .await?;
        }
        // try to update the parent_id
        if parent_id.is_truthy() && !parent_id.py_eq(&id_value(&dst_partner)?) {
            match dst_partner
                .call("write", &[Value::Object(vals! {"parent_id": parent_id.clone()})], &Object::new())
                .await
            {
                Ok(_) => {}
                Err(err) if matches!(err, OdooError::ValidationError(_)) => {
                    // Python logs the recordset (its repr); the port holds the id
                    merge_log!(info, "Skip recursive partner hierarchies for parent_id {parent_id} of partner: {dst_id}");
                }
                Err(err) => return Err(err),
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_merge_bank_accounts(self, src_partners, dst_partner)`
    /// (base_partner_merge.py:438): merge bank accounts of src_partners into
    /// dst_partner.
    ///
    /// :param src_partners: merge source res.partner recordset (does not include destination one)
    /// :param dst_partner: record of destination res.partner
    pub async fn _merge_bank_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let src_ids: Vec<i64> = p.opt("src_partners")?
            .ok_or_else(|| OdooError::internal("_merge_bank_accounts() missing 1 required positional argument: 'src_partners'"))?;
        let dst_id: i64 = p.opt("dst_partner")?
            .ok_or_else(|| OdooError::internal("_merge_bank_accounts() missing 1 required positional argument: 'dst_partner'"))?;
        p.done()?;
        let partner = recs.env().model("res.partner");
        let src_partners = partner.browse(src_ids);
        let dst_partner = partner.browse(vec![Id::Db(dst_id)]);

        let all_src_accounts = src_partners.with_context(vals! {"active_test": false}).recs("bank_ids").await?;
        let mut dst_accounts = dst_partner.with_context(vals! {"active_test": false}).recs("bank_ids").await?;

        for src_account in all_src_accounts.iter() {
            let src_number = src_account.get("sanitized_account_number").await?;
            let duplicate_account = dst_accounts
                .filtered(|account| {
                    let src_number = src_number.clone();
                    Box::pin(async move {
                        let number = account.get("sanitized_account_number").await?;
                        Ok(number.py_eq(&src_number))
                    })
                })
                .await?;
            if !duplicate_account.is_empty() {
                if src_account.get("active").await?.is_truthy() && !duplicate_account.get("active").await?.is_truthy() {
                    // Python: `duplicate_account.active = True`
                    duplicate_account.set("active", true).await?;
                }
                recs
                    .call(
                        "_update_foreign_keys_generic",
                        &[v!("res.partner.bank"), ids_value(&src_account)?, id_value(&duplicate_account)?],
                        &Object::new(),
                    )
                    .await?;
                recs
                    .call(
                        "_update_reference_fields_generic",
                        &[v!("res.partner.bank"), ids_value(&src_account)?, id_value(&duplicate_account)?],
                        &Object::new(),
                    )
                    .await?;
                src_account.sudo(true).call("unlink", &[], &Object::new()).await?;
            } else {
                let mut vals = Object::new();
                vals.insert("partner_id".to_string(), id_value(&dst_partner)?);
                src_account.sudo(true).call("write", &[Value::Object(vals)], &Object::new()).await?;
                // Python: `dst_accounts |= src_account`
                dst_accounts = dst_accounts.union_one(&src_account)?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_merge(self, partner_ids, dst_partner=None, extra_checks=True)`
    /// (base_partner_merge.py:458): private implementation of merge partner.
    ///
    /// :param partner_ids : ids of partner to merge
    /// :param dst_partner : record of destination res.partner
    /// :param extra_checks: pass False to bypass extra sanity check (e.g. email address)
    ///
    /// ``dst_partner`` is a recordset in Python; the registered form takes its
    /// id (0/None for none).
    pub async fn _merge(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_ids: Vec<i64> = p.opt("partner_ids")?
            .ok_or_else(|| OdooError::internal("_merge() missing 1 required positional argument: 'partner_ids'"))?;
        // Python: `dst_partner=None` -- a falsy value (None, False, 0) means "no
        // destination given"; `dst_partner_id` reads as `False` when unset
        let dst_partner_id: Option<i64> = p.opt::<i64>("dst_partner")?.filter(|id| *id != 0);
        let mut extra_checks: bool = p.get("extra_checks", true)?;
        p.done()?;

        // super-admin can be used to bypass extra checks
        if recs.env().is_admin().await? {
            extra_checks = false;
        }

        let partner = recs.env().model("res.partner");
        let partner_ids_recs = partner.browse(partner_ids).exists().await?;
        if partner_ids_recs.len() < 2 {
            return Ok(Ret::None);
        }

        if partner_ids_recs.len() > 3 {
            return Err(OdooError::user(
                "For safety reasons, you cannot merge more than 3 contacts together. You can re-open the wizard several times if needed.",
            ));
        }

        // check if the list of partners to merge contains child/parent relation
        let mut child_ids = partner.browse(());
        for partner_id in partner_ids_recs.iter() {
            let domain = v!([v!(["id", "child_of", Value::from_vec(vec![id_value(&partner_id)?])])]);
            let found = partner.search(&domain, 0, None, None).await?;
            child_ids = child_ids.union_one(&found.difference(&partner_id)?)?;
        }
        if !partner_ids_recs.intersect(&child_ids)?.is_empty() {
            return Err(OdooError::user("You cannot merge a contact with one of his parent."));
        }

        // check if the list of partners to merge are linked to more than one user
        let user_ids = partner_ids_recs
            .sudo(true)
            .with_context(vals! {"active_test": false})
            .mapped_recs("user_ids")
            .await?;
        if user_ids.len() > 1 {
            return Err(OdooError::user(
                "You cannot merge contacts linked to more than one user even if only one is active.",
            ));
        }

        if extra_checks {
            // Python: `len(set(partner.email for partner in partner_ids)) > 1`
            let mut emails = HashSet::new();
            for partner_id in partner_ids_recs.iter() {
                emails.insert(partner_id.get("email").await?.py_repr());
            }
            if emails.len() > 1 {
                return Err(OdooError::user(
                    "All contacts must have the same email. Only the Administrator can merge contacts with different emails.",
                ));
            }
        }

        // remove dst_partner from partners to merge
        let (dst_partner, src_partners) = match dst_partner_id.map(|id| partner.browse(vec![Id::Db(id)])) {
            Some(dst_partner) if !dst_partner.is_empty() && partner_ids_recs.contains(&dst_partner).unwrap_or(false) => {
                // Python: `src_partners = partner_ids - dst_partner`
                (dst_partner.clone(), partner_ids_recs.difference(&dst_partner)?)
            }
            _ => {
                let ordered_partners = ret_records(
                    recs.call("_get_ordered_partner", &[ids_value(&partner_ids_recs)?], &Object::new()).await?,
                    "_get_ordered_partner",
                )?;
                let dst_partner = ordered_partners.at(-1)?;
                // Python: `src_partners = ordered_partners[:-1]`
                let src_partners = ordered_partners.slice(0, Some(ordered_partners.len().saturating_sub(1)));
                (dst_partner, src_partners)
            }
        };
        merge_log!(info, "dst_partner: {:?}", dst_partner.id()?);

        // Make the company of all related users consistent with destination partner company
        let dst_company = dst_partner.recs("company_id").await?;
        if !dst_company.is_empty() {
            let company_id = dst_company.id()?.as_i64().unwrap_or_default();
            let mut vals = Object::new();
            vals.insert("company_ids".to_string(), Value::from_vec(vec![command_link(company_id)]));
            vals.insert("company_id".to_string(), Value::Int(company_id));
            partner_ids_recs
                .mapped_recs("user_ids")
                .await?
                .sudo(true)
                .call("write", &[Value::Object(vals)], &Object::new())
                .await?;
        }

        // Merge bank accounts before merging partners
        recs.call("_merge_bank_accounts", &[ids_value(&src_partners)?, id_value(&dst_partner)?], &Object::new()).await?;

        // call sub methods to do the merge
        recs.call("_update_foreign_keys", &[ids_value(&src_partners)?, id_value(&dst_partner)?], &Object::new()).await?;
        recs.call("_update_reference_fields", &[ids_value(&src_partners)?, id_value(&dst_partner)?], &Object::new()).await?;
        recs.call("_update_values", &[ids_value(&src_partners)?, id_value(&dst_partner)?], &Object::new()).await?;

        // Python: `self.env.add_to_compute(dst_partner._fields['partner_share'], dst_partner)`
        recs.env().add_to_compute(&odoo_orm::fields::field_key("res.partner", "partner_share"), &dst_partner)?;

        recs.call("_log_merge_operation", &[ids_value(&src_partners)?, id_value(&dst_partner)?], &Object::new()).await?;

        // delete source partner, since they are merged
        src_partners.sudo(true).call("unlink", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_log_merge_operation(self, src_partners, dst_partner)`
    /// (base_partner_merge.py:521).
    pub async fn _log_merge_operation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let src_ids: Vec<i64> = p.opt("src_partners")?
            .ok_or_else(|| OdooError::internal("_log_merge_operation() missing 1 required positional argument: 'src_partners'"))?;
        let dst_id: i64 = p.opt("dst_partner")?
            .ok_or_else(|| OdooError::internal("_log_merge_operation() missing 1 required positional argument: 'dst_partner'"))?;
        p.done()?;
        // Python: `'(uid = %s) merged the partners %r with %s'` -- `%r` of the
        // ids list
        merge_log!(info, "(uid = {}) merged the partners {:?} with {}", recs.env().uid(), Value::from_vec(src_ids), dst_id);
        Ok(Ret::None)
    }
}
