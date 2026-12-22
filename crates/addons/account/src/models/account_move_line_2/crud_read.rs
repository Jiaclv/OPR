//! The read/search/flush machinery of `account.move.line` ported by this unit
//! (`odoo/addons/account/models/account_move_line.py` lines 2010-2079 and
//! 2341-2355): the default read fields, the read/search entry points that
//! contextualize the cumulated-balance computation, the cache invalidation
//! propagating to the related moves, and the flush family forcing
//! `balance`/`amount_currency` together.

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::prelude::*;
use regex::Regex;

use super::helpers::ret_value;

/// `re.search(r'\bid\b', order)` — whether the order clause already mentions
/// the id column (search_fetch.py:2058).
static ID_ORDER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bid\b").expect("valid \\bid\\b regex"));

/// The fields `_get_default_read_fields` excludes
/// (account_move_line.py:2012).
const WEIRDOS: [&str; 5] = ["term_key", "epd_key", "epd_needed", "discount_allocation_key", "discount_allocation_needed"];

method! {
    /// `_get_default_read_fields(self)` (account_move_line.py:2011) —
    /// `@api.model`: every field but the Json key fields, which the RPC layer
    /// must never read implicitly.
    pub async fn _get_default_read_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // return [fname for fname in self.fields_get(attributes=())
        //         if fname not in weirdos]
        let fields = ret_value(
            recs.call("fields_get", &[], &vals! {"attributes": Value::Array(Vec::new())}).await?,
            "fields_get",
        )?;
        let names = match fields.as_object() {
            Some(fields) => fields.keys().cloned().collect::<Vec<_>>(),
            None => {
                return Err(OdooError::internal("fields_get() did not return a dict"));
            }
        };
        Ok(Ret::Value(Value::from_vec(
            names.into_iter().filter(|fname| !WEIRDOS.contains(&fname.as_str())).map(Value::from),
        )))
    }
}

method! {
    /// `read(self, fields=None, load='_classic_read')` (account_move_line.py:2015).
    pub async fn read(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Option<Vec<String>> = p.opt("fields")?;
        let load: String = p.get("load", "_classic_read".to_string())?;
        p.done()?;
        // fields = fields or self._get_default_read_fields()
        let fields = match fields {
            Some(fields) if !fields.is_empty() => fields,
            _ => {
                let default = ret_value(
                    recs.call("_get_default_read_fields", &[], &Object::new()).await?,
                    "_get_default_read_fields",
                )?;
                Vec::<String>::from_value(&default)?
            }
        };
        // return super().read(fields, load)
        let super_args = [
            Value::from_vec(fields.iter().map(|name| Value::from(name.as_str()))),
            Value::from(load.as_str()),
        ];
        cx.call_super(recs, &super_args, &Object::new()).await
    }
}

method! {
    /// `search_read(self, domain=None, fields=None, offset=0, limit=None,
    /// order=None, **read_kwargs)` (account_move_line.py:2020) — `@api.model`.
    pub async fn search_read(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Option<Value> = p.opt("domain")?;
        let fields: Option<Vec<String>> = p.opt("fields")?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<Value> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        // the remaining keywords are the `**read_kwargs` of `_read_format`
        let (read_args, read_kwargs) = p.remaining();
        if !read_args.is_empty() {
            return Err(OdooError::internal("search_read() takes no extra positional argument"));
        }
        // fields = fields or self._get_default_read_fields()
        let fields = match fields {
            Some(fields) if !fields.is_empty() => fields,
            _ => {
                let default = ret_value(
                    recs.call("_get_default_read_fields", &[], &Object::new()).await?,
                    "_get_default_read_fields",
                )?;
                Vec::<String>::from_value(&default)?
            }
        };
        // return super().search_read(domain, fields, offset, limit, order, **read_kwargs)
        let mut super_kwargs = read_kwargs.clone();
        super_kwargs.insert("offset".to_string(), Value::Int(offset));
        super_kwargs.insert(
            "limit".to_string(),
            limit.clone().unwrap_or(Value::Null),
        );
        super_kwargs.insert(
            "order".to_string(),
            order.map(|order| Value::from(order.as_str())).unwrap_or(Value::Null),
        );
        let super_args = [
            domain.clone().unwrap_or(Value::Null),
            Value::from_vec(fields.iter().map(|name| Value::from(name.as_str()))),
        ];
        cx.call_super(recs, &super_args, &super_kwargs).await
    }
}

method! {
    /// `invalidate_model(self, fnames=None, flush=True)` (account_move_line.py:2024):
    /// Invalidate cache of related moves.
    pub async fn invalidate_model(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        let flush: bool = p.get("flush", true)?;
        p.done()?;
        // if fnames is None or 'move_id' in fnames:
        //     field = self._fields['move_id']
        //     field_cache = field._get_cache(self.env)
        //     move_ids = {id_ for id_ in field_cache.values() if id_}
        //     if move_ids:
        //         self.env['account.move'].browse(move_ids).invalidate_recordset()
        if fnames.as_ref().is_none_or(|names| names.iter().any(|name| name == "move_id")) {
            let field = recs.class().get_field("move_id")?.clone();
            // `field._get_cache(self.env)`: the records of the model holding a
            // cached value for the field (`Cache::get_records`), then their
            // cached m2o values, the truthy ones only
            let cached = recs.env().cache().get_records(recs, &field, true).await?;
            let moves = cached.mapped_recs("move_id").await?;
            if !moves.is_empty() {
                moves.call("invalidate_recordset", &[], &Object::new()).await?;
            }
        }
        // return super().invalidate_model(fnames, flush)
        let mut super_kwargs = Object::new();
        super_kwargs.insert(
            "flush".to_string(),
            Value::from(flush),
        );
        cx.call_super(recs, &[fnames_arg(&fnames)], &super_kwargs).await
    }
}

method! {
    /// `invalidate_recordset(self, fnames=None, flush=True)` (account_move_line.py:2034):
    /// Invalidate cache of related moves.
    pub async fn invalidate_recordset(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        let flush: bool = p.get("flush", true)?;
        p.done()?;
        // if fnames is None or 'move_id' in fnames:
        //     field = self._fields['move_id']
        //     field_cache = field._get_cache(self.env)
        //     line_ids = set(self._ids)
        //     move_ids = {id_ for line_id, id_ in field_cache.items() if line_id in line_ids and id_}
        //     if move_ids:
        //         self.env['account.move'].browse(move_ids).invalidate_recordset()
        if fnames.as_ref().is_none_or(|names| names.iter().any(|name| name == "move_id")) {
            let field = recs.class().get_field("move_id")?.clone();
            // the cached values of `move_id` for exactly the records of `self`
            let values = recs.env().cache().get_values(recs, &field).await?;
            let move_ids: Vec<i64> = values
                .iter()
                .filter(|value| value.is_truthy())
                .filter_map(|value| value.as_i64())
                .collect();
            if !move_ids.is_empty() {
                let moves = recs.model("account.move").browse(move_ids);
                moves.call("invalidate_recordset", &[], &Object::new()).await?;
            }
        }
        // return super().invalidate_recordset(fnames, flush)
        let mut super_kwargs = Object::new();
        super_kwargs.insert("flush".to_string(), Value::from(flush));
        cx.call_super(recs, &[fnames_arg(&fnames)], &super_kwargs).await
    }
}

/// The `fnames` argument of the flush/invalidate super calls (`None` travels
/// as `None`, the list as a list of strings).
fn fnames_arg(fnames: &Option<Vec<String>>) -> Value {
    match fnames {
        None => Value::Null,
        Some(names) => Value::from_vec(names.iter().map(|name| Value::from(name.as_str()))),
    }
}

method! {
    /// `_search(self, domain, *args, **kwargs)` (account_move_line.py:2046) —
    /// `@api.model`: To enable computing the residual_at_date, the recon_limit
    /// date needs to be included in the context.
    pub async fn _search(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        p.done()?;
        // contextualized = self
        // if recon_limit := self._get_recon_limit_from_domain(domain):
        //     contextualized = contextualized.with_context(recon_limit=recon_limit)
        let recon_limit = super::helpers::ret_value(
            recs.call("_get_recon_limit_from_domain", &[domain.clone()], &Object::new()).await?,
            "_get_recon_limit_from_domain",
        )?;
        let contextualized = if recon_limit.is_truthy() {
            recs.with_context(vals! {"recon_limit": recon_limit})
        } else {
            recs.clone()
        };
        // return super(AccountMoveLine, contextualized)._search(domain, *args, **kwargs)
        cx.call_super(&contextualized, args, kwargs).await
    }
}

method! {
    /// `search_fetch(self, domain, field_names=None, offset=0, limit=None,
    /// order=None)` (account_move_line.py:2054) — `@api.model`: Add the domain
    /// and order by in order to compute the cumulated balance in
    /// `_compute_cumulated_balance`.
    pub async fn search_fetch(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let field_names: Option<Vec<String>> = p.opt("field_names")?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<Value> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        p.done()?;
        // order = (order or self._order)
        let mut order = match order {
            Some(order) if !order.is_empty() => order,
            _ => recs.class().order().to_string(),
        };
        // if not re.search(r'\bid\b', order):
        //     # Make an explicit order because we will need to reverse it
        //     order += ', id'
        if !ID_ORDER_RE.is_match(&order) {
            order.push_str(", id");
        }
        // contextualized = self.with_context(
        //     domain_cumulated_balance=to_tuple(domain or []),
        //     order_cumulated_balance=order,
        // )
        let contextualized = recs.with_context(vals! {
            "domain_cumulated_balance": to_tuple(&domain),
            "order_cumulated_balance": Value::from(order.as_str()),
        });
        // if recon_limit := contextualized._get_recon_limit_from_domain(domain):
        //     contextualized = contextualized.with_context(recon_limit=recon_limit)
        let recon_limit = super::helpers::ret_value(
            contextualized
                .call("_get_recon_limit_from_domain", &[domain.clone()], &Object::new())
                .await?,
            "_get_recon_limit_from_domain",
        )?;
        let contextualized = if recon_limit.is_truthy() {
            contextualized.with_context(vals! {"recon_limit": recon_limit})
        } else {
            contextualized
        };
        // return super(AccountMoveLine, contextualized).search_fetch(
        //     domain, field_names, offset, limit, order)
        let super_args = [
            domain,
            fnames_arg(&field_names),
            Value::Int(offset),
            limit.unwrap_or(Value::Null),
            Value::from(order.as_str()),
        ];
        cx.call_super(&contextualized, &super_args, &Object::new()).await
    }
}

/// `to_tuple(t)` (account_move_line.py:2055): lists and tuples (and `Domain`
/// objects, whose legacy form is a list) become tuples, recursively.
pub(crate) fn to_tuple(value: &Value) -> Value {
    match value {
        Value::Array(items) | Value::Tuple(items) => {
            Value::Tuple(items.iter().map(to_tuple).collect::<Vec<_>>())
        }
        other => other.clone(),
    }
}

method! {
    /// `_get_recon_limit_from_domain(self, domain)` (account_move_line.py:2070):
    /// the `open_on` recon limit the domain carries, if any.
    pub async fn _get_recon_limit_from_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", Value::Null)?;
        p.done()?;
        // for condition in Domain(domain).optimize_dynamic(self).iter_conditions():
        //     match condition.field_expr, condition.operator, condition.value:
        //         case 'open_on', '<=', date() as recon_limit: return recon_limit
        //         case 'open_on', '<', date() as recon_limit:
        //             return fields.Date.add(recon_limit, days=-1)
        //         case 'open_on', 'in', _ as recon_limit_collection:
        //             return max(recon_limit_collection)
        //
        // The `DomainCondition` internals are `pub(crate)` (unit orm-domain),
        // so the port walks the legacy form of the optimized domain instead:
        // its 3-element leaves are the `(field_expr, operator, value)` triples,
        // in the same order `iter_conditions` yields them.
        let optimized = Domain::new(&domain)?.optimize_dynamic(recs).await?;
        for item in optimized.iter_legacy() {
            let Some(items) = item.as_slice() else { continue };
            if items.len() != 3 {
                continue;
            }
            let (Some(field_expr), Some(operator)) = (items[0].as_str(), items[1].as_str()) else {
                continue;
            };
            if field_expr != "open_on" {
                continue;
            }
            match operator {
                "<=" => {
                    if let Value::Date(recon_limit) = &items[2] {
                        return Ok(Ret::Value(Value::Date(*recon_limit)));
                    }
                }
                "<" => {
                    if let Value::Date(recon_limit) = &items[2] {
                        // fields.Date.add(recon_limit, days=-1)
                        let previous = recon_limit.pred_opt().ok_or_else(|| {
                            OdooError::internal("date out of range: fields.Date.add(recon_limit, days=-1)")
                        })?;
                        return Ok(Ret::Value(Value::Date(previous)));
                    }
                }
                "in" => {
                    // return max(recon_limit_collection)
                    let mut max: Option<chrono::NaiveDate> = None;
                    for value in items[2].as_slice().unwrap_or_default() {
                        if let Value::Date(date) = value {
                            max = Some(match max {
                                Some(current) if current > *date => current,
                                _ => *date,
                            });
                        }
                    }
                    if let Some(max) = max {
                        return Ok(Ret::Value(Value::Date(max)));
                    }
                }
                _ => {}
            }
        }
        Ok(Ret::Value(Value::Null))
    }
}

method! {
    /// `_parse_flush_fnames(self, fnames)` (account_move_line.py:2341).
    pub async fn _parse_flush_fnames(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        p.done()?;
        // if fnames and {'balance', 'amount_currency'} & set(fnames):
        //     # flush the amount currency to avoid triggering
        //     # check_amount_currency_balance_sign
        //     fnames = {'balance', 'amount_currency'} | set(fnames)
        // return fnames
        let parse = |fnames: Option<Vec<String>>| -> Option<Vec<String>> {
            let names = fnames?;
            if !names.is_empty()
                && names.iter().any(|name| name == "balance" || name == "amount_currency")
            {
                let mut merged = vec!["balance".to_string(), "amount_currency".to_string()];
                for name in names {
                    if !merged.contains(&name) {
                        merged.push(name);
                    }
                }
                return Some(merged);
            }
            Some(names)
        };
        let _ = recs;
        let fnames = parse(fnames);
        Ok(Ret::Value(fnames_arg(&fnames)))
    }
}

method! {
    /// `flush_recordset(self, fnames=None)` (account_move_line.py:2347).
    pub async fn flush_recordset(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        p.done()?;
        // return super().flush_recordset(self._parse_flush_fnames(fnames))
        let parsed = super::helpers::ret_value(
            recs.call("_parse_flush_fnames", &[fnames_arg(&fnames)], &Object::new()).await?,
            "_parse_flush_fnames",
        )?;
        cx.call_super(recs, &[parsed], &Object::new()).await
    }
}

method! {
    /// `flush_model(self, fnames=None)` (account_move_line.py:2350).
    pub async fn flush_model(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        p.done()?;
        // return super().flush_model(self._parse_flush_fnames(fnames))
        let parsed = super::helpers::ret_value(
            recs.call("_parse_flush_fnames", &[fnames_arg(&fnames)], &Object::new()).await?,
            "_parse_flush_fnames",
        )?;
        cx.call_super(recs, &[parsed], &Object::new()).await
    }
}

method! {
    /// `_valid_field_parameter(self, field, name)` (account_move_line.py:2353):
    /// EXTENDS models — the `tracking` parameter is accepted on top of the
    /// base ones.
    ///
    /// Deviation: Python takes the `Field` object itself, which cannot travel
    /// through `call` (contract §13); the registered form takes the field
    /// *name*, like `_fetch_field`. The base check is
    /// `odoo_orm::models::valid_field_parameter` (the port of
    /// `BaseModel._valid_field_parameter`).
    pub async fn _valid_field_parameter(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field", String::new())?;
        let name: String = p.get("name", String::new())?;
        p.done()?;
        // return name == 'tracking' or super()._valid_field_parameter(field, name)
        if name == "tracking" {
            return Ok(Ret::Value(v!(true)));
        }
        let field = recs.class().get_field(&field_name)?;
        Ok(Ret::Value(Value::from(odoo_orm::models::valid_field_parameter(field, &name))))
    }
}
