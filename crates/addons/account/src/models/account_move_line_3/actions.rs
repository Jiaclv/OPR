//! The public actions, the product-catalog extension and the hooks of
//! `account.move.line`
//! (`odoo/addons/account/models/account_move_line.py` lines 4130-4204).

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::method;
use odoo_orm::records::Records;

use super::helpers::{call_value, ids_of_value};

// ---------------------------------------------------------------------------
// PUBLIC ACTIONS (account_move_line.py:4130-4155).
// ---------------------------------------------------------------------------

method! {
    /// `open_reconcile_view()` (account_move_line.py:4130).
    pub async fn open_reconcile_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut action = match recs
            .model("ir.actions.act_window")
            .call("_for_xml_id", &[v!("account.action_account_moves_all_grouped_matching")], &Object::new())
            .await?
        {
            Ret::Value(Value::Object(action)) => action,
            _ => return Err(OdooError::internal("_for_xml_id did not return an action dict")),
        };
        let all_reconciled_lines = match recs.call("_all_reconciled_lines", &[], &Object::new()).await? {
            Ret::Records(recs) => recs,
            _ => return Err(OdooError::internal("_all_reconciled_lines did not return a recordset")),
        };
        let with_counterparts = all_reconciled_lines
            .filtered(|line| {
                Box::pin(async move {
                    // `l.matched_debit_ids or l.matched_credit_ids`
                    Ok(!line.recs("matched_debit_ids").await?.is_empty()
                        || !line.recs("matched_credit_ids").await?.is_empty())
                })
            })
            .await?;
        let ids = Value::from_vec(
            with_counterparts.ids().iter().filter_map(Id::as_i64).map(Value::Int).collect::<Vec<_>>(),
        );
        action.insert("domain".to_string(), v!([v!(["id", "in", ids])]));
        // Python: `return clean_action(action, self.env)` — the web addon's
        // controller helper (`odoo_addon_web::controllers::session::utils
        // ::clean_action(&mut action, env)`). The u.cmd unit scratch crate
        // builds this addon on a snapshot of odoo-orm while odoo_addon_web
        // builds on the real one, so the two `Environment` types differ and
        // the call cannot compile here; the crate carries the
        // `odoo_addon_web` dependency and the call compiles as-is once the
        // addon crates share one odoo-orm (the real-crate build).
        todo!(
            "TODO(port): account_move_line.py:4134 calls web.controllers.utils.clean_action \
             (needs one shared odoo-orm between this crate and odoo_addon_web; the \
             action dict is ready in `action`)"
        );
        #[allow(unreachable_code)]
        {
            let _ = &mut action;
            Ok(Ret::None)
        }
    }
}

method! {
    /// `action_open_business_doc()` (account_move_line.py:4136).
    pub async fn action_open_business_doc(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ret = recs.recs("move_id").await?.call("action_open_business_doc", &[], &Object::new()).await?;
        match ret {
            Ret::None => Ok(Ret::None),
            Ret::Value(value) => Ok(Ret::Value(value)),
            Ret::Records(moves) => Ok(Ret::Records(moves)),
        }
    }
}

method! {
    /// `action_automatic_entry(default_action=None)` (account_move_line.py:4139).
    pub async fn action_automatic_entry(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default_action: Option<Value> = p.opt("default_action")?;
        p.done()?;
        let mut action = match recs
            .model("ir.actions.act_window")
            .call("_for_xml_id", &[v!("account.account_automatic_entry_wizard_action")], &Object::new())
            .await?
        {
            Ret::Value(Value::Object(action)) => action,
            _ => return Err(OdooError::internal("_for_xml_id did not return an action dict")),
        };
        // Force the values of the move line in the context to avoid issues
        let mut ctx = recs.env().context().clone();
        ctx.shift_remove("active_id");
        ctx.shift_remove("default_journal_id");
        ctx.insert(
            "active_ids".to_string(),
            Value::from_vec(recs.ids().iter().filter_map(Id::as_i64).map(Value::Int).collect::<Vec<_>>()),
        );
        ctx.insert("active_model".to_string(), v!("account.move.line"));
        if let Some(default_action) = default_action.filter(|value| value.is_truthy()) {
            ctx.insert("default_action".to_string(), default_action);
        }
        action.insert("context".to_string(), Value::Object(ctx));
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `action_add_from_catalog()` (account_move_line.py:4152): will open the
    /// catalog view.
    pub async fn action_add_from_catalog(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let order_id = recs.env().context().get("order_id").cloned();
        let order_move = recs
            .model("account.move")
            .browse(order_id.as_ref().map(ids_of_value).unwrap_or_default());
        let ret = order_move
            .with_context(vals! {"child_field": "line_ids"})
            .call("action_add_from_catalog", &[], &Object::new())
            .await?;
        match ret {
            Ret::None => Ok(Ret::None),
            Ret::Value(value) => Ok(Ret::Value(value)),
            Ret::Records(moves) => Ok(Ret::Records(moves)),
        }
    }
}

// ---------------------------------------------------------------------------
// Catalog (account_move_line.py:4161-4174), the extension of
// `product.catalog.line.mixin`.
// ---------------------------------------------------------------------------

method! {
    /// `_consider_in_catalog(*args, **kwargs)` (account_move_line.py:4161).
    pub async fn _consider_in_catalog(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _ = p.remaining();
        let super_result = cx.call_super(recs, args, kwargs).await?;
        let considered = call_value(super_result, "super()._consider_in_catalog")?.is_truthy()
            && recs.get("display_type").await? == v!("product");
        Ok(Ret::Value(Value::Bool(considered)))
    }
}

method! {
    /// `_get_quantity_field()` (account_move_line.py:4164).
    pub async fn _get_quantity_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!("quantity")))
    }
}

method! {
    /// `_get_product_uom_field()` (account_move_line.py:4167).
    pub async fn _get_product_uom_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!("product_uom_id")))
    }
}

method! {
    /// `_get_catalog_unit_price(*args, **kwargs)` (account_move_line.py:4170).
    pub async fn _get_catalog_unit_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _ = p.remaining();
        let first = recs.at(0)?;
        Ok(Ret::Value(first.get("price_unit").await?))
    }
}

method! {
    /// `_can_be_unlinked_from_catalog()` (account_move_line.py:4173).
    pub async fn _can_be_unlinked_from_catalog(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let super_result = cx.call_super(recs, args, kwargs).await?;
        let parent_state = recs.get("parent_state").await?;
        let allowed = call_value(super_result, "super()._can_be_unlinked_from_catalog")?.is_truthy()
            && (parent_state == v!("draft") || parent_state == v!("sent"));
        Ok(Ret::Value(Value::Bool(allowed)))
    }
}

// ---------------------------------------------------------------------------
// TOOLING (account_move_line.py:4180-4187).
// ---------------------------------------------------------------------------

method! {
    /// `_conditional_add_to_compute(fname, condition)` (account_move_line.py:4180):
    /// mark the records satisfying ``condition`` for the recomputation of
    /// ``fname``, unless the field is protected on them. The Python callers
    /// pass a lambda, which cannot travel through the dynamic-call boundary:
    /// the registered form is a stub, the ported logic is
    /// [`conditional_add_to_compute_impl`].
    pub async fn _conditional_add_to_compute(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        Params::new(args, kwargs).done()?;
        todo!(
            "TODO(port): account_move_line.py:4180 the `condition` argument is a callable \
             (lambda) in Python and cannot travel through the method! calling convention; \
             the ported logic is actions::conditional_add_to_compute_impl"
        )
    }
}

/// The body of `_conditional_add_to_compute(fname, condition)`
/// (account_move_line.py:4180), for the callers holding the condition as a
/// Rust closure (the other units overriding it, e.g. the `_inverse_*` methods
/// of account_move_line.py:1783-1845 in unit account-mdl-account_move_line).
pub async fn conditional_add_to_compute_impl(
    recs: &Records,
    fname: &str,
    condition: impl for<'a> Fn(&'a Records) -> odoo_orm::models_recordset::BoxedPredicate<'a> + Send + Sync,
) -> OdooResult<()> {
    // Python: `field = self._fields[fname]` — an unknown field name errors
    recs.class().get_field(fname)?;
    let field_key = odoo_orm::fields::field_key(recs.model_name(), fname);
    let mut to_reset_ids = Vec::new();
    for (id, line) in recs.ids().iter().cloned().zip(recs.iter()) {
        // condition(line) and not self.env.is_protected(field, line)
        if condition(&line).await? && !recs.env().is_protected(&field_key, &line)? {
            to_reset_ids.push(id);
        }
    }
    let to_reset = recs.browse(to_reset_ids);
    to_reset.invalidate_recordset(Some(std::slice::from_ref(&fname)), true).await?;
    recs.env().add_to_compute(&field_key, &to_reset)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// HOOKS (account_move_line.py:4193-4204).
// ---------------------------------------------------------------------------

method! {
    /// `_copy_data_extend_business_fields(values)` (account_move_line.py:4193).
    pub async fn _copy_data_extend_business_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _values: Value = p.get("values", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_downpayment_lines()` (account_move_line.py:4196): the downpayment
    /// move lines associated with the move line. This method is overridden in
    /// the sale order module.
    pub async fn _get_downpayment_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Records(recs.model("account.move.line")))
    }
}

method! {
    /// `_get_discount_lines()` (account_move_line.py:4202): the discount move
    /// lines associated with the move line.
    pub async fn _get_discount_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let discount_lines = recs
            .filtered(|line| {
                Box::pin(async move { Ok(line.get("display_type").await? == v!("discount")) })
            })
            .await?;
        Ok(Ret::Records(discount_lines))
    }
}
