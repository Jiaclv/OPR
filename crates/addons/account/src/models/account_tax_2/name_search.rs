//! The name-search rewriting of `account_tax.py`: `name_search`
//! (lines 262-281), `_parse_name_search` (lines 481-503) and `_search`
//! (lines 505-520).

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use regex::Regex;

/// `regex = r"(\"[^\"]*\")"` (account_tax.py:494): one or more quoted parts.
static QUOTED_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(\"[^\"]*\")"#).expect("quoted regex"));

/// `r"\W+"` (account_tax.py:502): runs of non-word characters.
static NON_WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\W+").expect("non-word regex"));

method! {
    /// `name_search(name='', domain=None, operator='ilike', limit=100)` —
    /// `@api.model @api.readonly` (account_tax.py:262): intercept the search
    /// on the name fields to allow searching more freely on taxes.
    pub async fn name_search(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        let domain_value: Option<Value> = p.opt("domain")?;
        let operator: String = p.get("operator", "ilike".to_string())?;
        let limit: i64 = p.get("limit", 100)?;
        p.done()?;
        // domain = Domain(domain or Domain.TRUE)
        let mut domain = match domain_value {
            Some(domain) if domain.is_truthy() => odoo_orm::domains::Domain::new(&domain)?,
            _ => odoo_orm::domains::Domain::true_(),
        };
        if recs.env().context().contains_key("search_default_domestictax") {
            domain = domain.and_(
                odoo_orm::domains::Domain::condition("fiscal_position_ids", "=", Value::Bool(false)).or_(
                    odoo_orm::domains::Domain::condition("fiscal_position_ids.is_domestic", "=", Value::Bool(true)),
                ),
            );
        }
        let fp_id = recs.env().context().get("dynamic_fiscal_position_id").cloned();
        if fp_id.as_ref().map(Value::is_truthy).unwrap_or(false) {
            let fp_value = fp_id.as_ref().expect("fp_id checked above");
            let fp_int = fp_value
                .to_i64()
                .ok_or_else(|| OdooError::internal("int() argument should be a string or a number"))?;
            domain = domain.and_(odoo_orm::domains::Domain::condition(
                "fiscal_position_ids",
                "in",
                Value::from_vec(vec![Value::Bool(false), Value::Int(fp_int)]),
            ));
        }
        if recs.env().context().get("hide_original_tax_ids").map(Value::is_truthy).unwrap_or(false)
            && fp_id.as_ref().map(Value::is_truthy).unwrap_or(false)
        {
            // Python: `domain &= Domain('replacing_tax_ids', 'not any', domain)
            //          | Domain.custom(to_sql=lambda table: SQL(
            //              "EXISTS (SELECT 1 FROM %s WHERE %s = %s AND %s = %s)", ...))`
            // `Domain.custom` carries a SQL closure that cannot cross the
            // Value-based dynamic call boundary to `super().name_search`.
            todo!("TODO(port): account_tax.py:271 Domain.custom(to_sql=...) cannot travel through the Value-based call boundary (orm-search)")
        }
        let domain_value = Value::from_vec(domain.iter_legacy());
        cx.call_super(
            recs,
            &[Value::from(name.as_str()), domain_value, Value::from(operator.as_str()), Value::from(limit)],
            kwargs,
        )
        .await
    }
}

/// `_parse_name_search(name)` (account_tax.py:481, a `@staticmethod`): parse
/// the name to search the taxes faster.
///
/// Technical:  0EUM      => 0%E%U%M
///             21M       => 2%1%M%   where the % represents 0, 1 or multiple
///                                     characters in a SQL 'LIKE' search.
///             21" M"    => 2%1% M%
///             21" M"co  => 2%1% M%c%o%
/// Examples:   0EUM      => VAT 0% EU M.
///             21M       => 21% M , 21% EU M, 21% M.Cocont and 21% EX M.
///             21" M"    => 21% M and 21% M.Cocont.
///             21" M"co  => 21% M.Cocont.
///
/// Note: the "Technical" lines of the Python docstring show a trailing `%`
/// that the code does not add; the port implements the code (`21M` gives
/// `2%1%M`), the examples are about matching.
pub(crate) fn parse_name_search(name: &str) -> String {
    // list_name = re.split(regex, name): with a capturing group, Python keeps
    // the separators (and the possibly empty remains) in the list
    let mut list_name: Vec<String> = Vec::new();
    let mut last = 0;
    for matched in QUOTED_RE.find_iter(name) {
        list_name.push(name[last..matched.start()].to_string());
        list_name.push(matched.as_str().to_string());
        last = matched.end();
    }
    list_name.push(name[last..].to_string());
    for item in list_name.iter_mut() {
        if item.is_empty() {
            continue;
        }
        if QUOTED_RE.is_match(item) {
            *item = format!("%{}%", item.replace('%', "_").replace('"', ""));
        } else {
            // '%'.join(re.sub(r"\W+", "", name))
            let cleaned = NON_WORD_RE.replace_all(item, "").into_owned();
            *item = cleaned.chars().map(String::from).collect::<Vec<_>>().join("%");
        }
    }
    list_name.join("")
}

method! {
    /// `_parse_name_search(name)` as a model method: the static function
    /// above (the port keeps the calling convention of every method).
    pub async fn _parse_name_search(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        p.done()?;
        Ok(Ret::Value(Value::from(parse_name_search(&name))))
    }
}

method! {
    /// `_search(domain, *args, **kwargs)` — `@api.model` (account_tax.py:505):
    /// intercept the search on `name` to allow searching more freely on taxes
    /// when using `like` or `ilike`.
    pub async fn _search(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let (rest_args, rest_kwargs) = p.remaining();
        // domain = Domain(domain).map_conditions(preprocess_name): the port
        // rewrites the matching conditions of the legacy domain value, which
        // keeps every other element (boolean leaves, custom domains) as is
        let mut new_args = vec![preprocess_name_conditions(&domain)];
        new_args.extend(rest_args);
        cx.call_super(recs, &new_args, &rest_kwargs).await
    }
}

/// The `preprocess_name` closure of `_search` (account_tax.py:511): the
/// `like`/`ilike` conditions on `name`/`display_name` with a string value get
/// the parsed pattern.
pub(crate) fn preprocess_name_conditions(value: &Value) -> Value {
    match value {
        Value::Array(items) | Value::Tuple(items) => {
            if items.len() == 3
                && matches!(items[0].as_str(), Some("name" | "display_name"))
                && matches!(items[1].as_str(), Some("like" | "ilike"))
                && items[2].as_str().is_some()
            {
                // Domain(cond.field_expr, cond.operator, _parse_name_search(cond.value))
                return Value::Array(vec![
                    items[0].clone(),
                    items[1].clone(),
                    Value::from(parse_name_search(items[2].as_str().expect("checked above"))),
                ]);
            }
            Value::Array(items.iter().map(preprocess_name_conditions).collect())
        }
        other => other.clone(),
    }
}
