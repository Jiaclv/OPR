//! The action methods of `account.move.line` ported by this unit
//! (`odoo/addons/account/models/account_move_line.py` lines 1754-1775): the
//! registration of a payment on journal items.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

method! {
    /// `action_payment_items_register_payment(self)`
    /// (account_move_line.py:1754).
    pub async fn action_payment_items_register_payment(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let p = Params::new(args, kwargs);
        p.done()?;
        // return self.action_register_payment(ctx={'default_group_payment': True})
        let ctx = vals! {"default_group_payment": true};
        let ret = recs.call("action_register_payment", &[], &ctx).await?;
        Ok(super::helpers::call_value(ret).into())
    }
}

method! {
    /// `action_register_payment(self, ctx=None)` (account_move_line.py:1757):
    /// Open the account.payment.register wizard to pay the selected journal
    /// items.
    ///
    /// :return: An action opening the account.payment.register wizard.
    pub async fn action_register_payment(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let ctx: Option<Object> = p.opt("ctx")?;
        p.done()?;
        // context = {
        //     'active_model': 'account.move.line',
        //     'active_ids': self.ids,
        // }
        // if ctx:
        //     context.update(ctx)
        let mut context = Object::new();
        context.insert("active_model".to_string(), v!("account.move.line"));
        context.insert(
            "active_ids".to_string(),
            Value::from_vec(super::helpers::ids_list_value_of(recs)),
        );
        if let Some(ctx) = ctx {
            for (key, value) in &ctx {
                context.insert(key.clone(), value.clone());
            }
        }
        // return {
        //     'name': _('Pay'),
        //     'res_model': 'account.payment.register',
        //     'view_mode': 'form',
        //     'views': [[False, 'form']],
        //     'context': context,
        //     'target': 'new',
        //     'type': 'ir.actions.act_window',
        // }
        let mut action = Object::new();
        action.insert("name".to_string(), v!("Pay"));
        action.insert("res_model".to_string(), v!("account.payment.register"));
        action.insert("view_mode".to_string(), v!("form"));
        action.insert("views".to_string(), v!([v!([false, "form"])]));
        action.insert("context".to_string(), Value::Object(context));
        action.insert("target".to_string(), v!("new"));
        action.insert("type".to_string(), v!("ir.actions.act_window"));
        Ok(Ret::Value(Value::Object(action)))
    }
}
