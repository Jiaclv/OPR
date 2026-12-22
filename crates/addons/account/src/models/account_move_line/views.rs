//! The view / read-group overrides of `AccountMoveLine`
//! (`odoo/addons/account/models/account_move_line.py` lines 577-616).

use odoo::prelude::*;

use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::prelude::*;

method! {
    /// `get_views(self, views, options=None)` (account_move_line.py:577):
    /// drop every additional action from the toolbar of the
    /// `account.move.line.payment.list` view.
    pub async fn get_views(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _views: Value = p.get("views", Value::Null)?;
        let _options: Value = p.get("options", Value::Null)?;
        p.done()?;
        let ret = cx.call_super(recs, args, kwargs).await?;
        let mut res = match ret {
            Ret::Value(value) => value,
            Ret::None => Value::Bool(false),
            Ret::Records(_) => {
                return Err(OdooError::internal("get_views did not return a dict"));
            }
        };
        // Python: `res['views'].get('list') and
        //          self.env['ir.ui.view'].sudo().browse(res['views']['list']['id']).name ==
        //          "account.move.line.payment.list"`
        let list_value = res
            .get("views")
            .and_then(Value::as_object)
            .and_then(|views| views.get("list"))
            .cloned();
        let is_payment_list = match list_value {
            // Python truthiness: a missing/empty dict reads as False
            Some(list) if list.is_truthy() => {
                match list.get("id").and_then(Value::as_i64) {
                    Some(id) => {
                        let name = recs
                            .model("ir.ui.view")
                            .sudo(true)
                            .browse(vec![Id::Db(id)])
                            .get("name")
                            .await?;
                        name.as_str() == Some("account.move.line.payment.list")
                    }
                    // Python would raise a KeyError on a missing 'id'
                    None => false,
                }
            }
            _ => false,
        };
        if is_payment_list {
            // `toolbar := res['views']['list'].get('toolbar')` — an empty dict is
            // falsy in Python, like a missing one.
            if let Some(toolbar) = res
                .as_object_mut()
                .and_then(|res| res.get_mut("views"))
                .and_then(Value::as_object_mut)
                .and_then(|views| views.get_mut("list"))
                .and_then(Value::as_object_mut)
                .and_then(|list| list.get_mut("toolbar"))
                .and_then(Value::as_object_mut)
                .filter(|toolbar| !toolbar.is_empty())
            {
                // We dont want any additionnal action in the
                // "account.move.line.payment.list" view toolbar
                toolbar.insert("action".to_string(), Value::from_vec(Vec::<Value>::new()));
            }
        }
        Ok(Ret::Value(res))
    }
}

method! {
    /// `_get_view(self, view_id=None, view_type='form', **options)`
    /// (account_move_line.py:586): add a Ledger filter group to the search
    /// view, one filter per journal group.
    pub async fn _get_view(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _view_id: Value = p.opt("view_id")?.unwrap_or(Value::Null);
        let view_type: String = p.get("view_type", "form".to_string())?;
        let _options = p.remaining(); // **options
        p.done()?;
        let ret = cx.call_super(recs, args, kwargs).await?;
        if view_type == "search" {
            // Python: `target_filter = arch.xpath("//filter[@name='no_st_line_id']")`, then the
            // `E.filter` / `E.separator` builders below (a `Ledger` group holding one filter per
            // journal group). The port has no lxml: the arch is a `Value`, and the `_get_view`
            // contract (what the arch value carries and what must come back) is defined by the
            // web addon that implements the base `_get_view`.
            todo!("TODO(port): account_move_line.py:590 uses lxml on the view arch (unit web-base-1 defines the _get_view contract)")
        }
        Ok(ret)
    }
}

method! {
    /// `formatted_read_group(self, domain, groupby=(), aggregates=(), having=(),
    /// offset=0, limit=None, order=None)` (account_move_line.py:609): display
    /// the lines without journal group under a `Local Gaap` pseudo-group.
    pub async fn formatted_read_group(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        {
            let mut p = Params::new(args, kwargs);
            let _domain: Value = p.get("domain", Value::Null)?;
            let _groupby: Value = p.get("groupby", Value::Null)?;
            let _aggregates: Value = p.get("aggregates", Value::Null)?;
            let _having: Value = p.get("having", Value::Null)?;
            let _offset: Value = p.get("offset", Value::Null)?;
            let _limit: Value = p.get("limit", Value::Null)?;
            let _order: Value = p.get("order", Value::Null)?;
            p.done()?;
        }
        let ret = cx.call_super(recs, args, kwargs).await?;
        let mut res = match ret {
            Ret::Value(value) => value,
            Ret::None => Value::Bool(false),
            Ret::Records(_) => {
                return Err(OdooError::internal("formatted_read_group did not return a list"));
            }
        };
        // Python: `for data in res: if 'journal_group_id' in data:
        //          if not data.get('journal_group_id'): data['journal_group_id'] = (0, _("Local Gaap"))`
        if let Some(rows) = res.as_array_mut() {
            for row in rows.iter_mut() {
                let Some(data) = row.as_object_mut() else { continue };
                if let Some(journal_group_id) = data.get("journal_group_id") {
                    if !journal_group_id.is_truthy() {
                        data.insert("journal_group_id".to_string(), Value::from((0i64, "Local Gaap")));
                    }
                }
            }
        }
        Ok(Ret::Value(res))
    }
}
