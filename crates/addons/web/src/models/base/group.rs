//! Port of `odoo/addons/web/models/models.py` lines 36-1300, the grouped-read
//! side of the `Base` extension (unit web-base-1): `web_read_group`,
//! `formatted_read_group`, `formatted_read_grouping_sets` and their helpers
//! (`_formatted_read_group_with_length`, `_add_groupby_values`,
//! `_get_read_group_order`, `_open_groups`, `_web_read_group_field_expand`,
//! `_web_read_group_expand`, `_web_read_group_fill_temporal`).

use odoo::prelude::*;

use odoo_orm::domains::Domain;
use odoo_orm::fields::{determine_group_expand, ExpandedGroups, FieldDef, FieldType, GroupValues};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;
use odoo_tools::date_utils::{self, DateOrDatetime, RelativeDelta};

use super::read::web_read_dispatch;
use super::{date_to_date, id_key, raw_groupby_value, REGEX_ORDER, MAX_NUMBER_OPENED_GROUPS};

/// The legacy list form of a domain (`list(domain)`), the shape the method
/// calls travel in.
pub(crate) fn domain_to_value(domain: &Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// `web_read_group`'s order parsing (models.py:714-726): the `{fname_and_property:
/// "<DIRECTION> <NULLS>"}` dict the order string is split into.
pub(crate) fn parse_web_read_group_order(order: Option<&str>) -> OdooResult<Object> {
    let mut dict_order = Object::new();
    let Some(order) = order else {
        return Ok(dict_order);
    };
    // Python: `for order_part in (order.split(',') if order else ())`
    for order_part in order.split(',') {
        let Some(order_match) = REGEX_ORDER.captures(order_part) else {
            // Python: `raise ValueError(f"Invalid order {order!r} for web_read_group()")`
            return Err(OdooError::internal(format!(
                "Invalid order {} for web_read_group()",
                Value::from(order).py_repr()
            )));
        };
        let mut fname_and_property = order_match
            .name("field")
            .expect("regex_order has a field group")
            .as_str()
            .to_string();
        if let Some(property) = order_match.name("property") {
            fname_and_property = format!("{fname_and_property}.{}", property.as_str());
        }
        let mut direction = order_match
            .name("direction")
            .map(|m| m.as_str().to_uppercase())
            .unwrap_or_else(|| "ASC".to_string());
        if let Some(nulls) = order_match.name("nulls") {
            direction = format!("{direction} {}", nulls.as_str().to_uppercase());
        }
        dict_order.insert(fname_and_property, Value::from(direction));
    }
    Ok(dict_order)
}

//
// _get_read_group_order (models.py:840)
//

/// `_get_read_group_order(dict_order, groupby, aggregates)`: the order string
/// compatible with `_read_group` and with the record search of the opened
/// groups. The body of the registered [`_get_read_group_order`].
pub(crate) async fn get_read_group_order(
    recs: &Records,
    dict_order: &Object,
    groupby: &[String],
    aggregates: &[String],
) -> OdooResult<String> {
    if dict_order.is_empty() {
        return Ok(groupby.join(", "));
    }
    let mut groupby: Vec<String> = groupby.to_vec();
    let mut order_spec: Vec<String> = Vec::new();
    for (fname, direction) in dict_order {
        let direction = direction.as_str().unwrap_or_default();
        if fname == "__count" {
            order_spec.push(format!("{fname} {direction}"));
            continue;
        }
        // Python: `for group in list(groupby): if fname == group or group.startswith(f"{fname}:"): ...
        //     break` / `else:` — the groupby term matching the ordered field is
        // moved into the order
        let mut matched: Option<usize> = None;
        for (index, group) in groupby.iter().enumerate() {
            if fname == group || group.starts_with(&format!("{fname}:")) {
                matched = Some(index);
                break;
            }
        }
        if let Some(index) = matched {
            let group = groupby.remove(index);
            order_spec.push(format!("{group} {direction}"));
            continue;
        }
        // Python: the aggregates are tried next
        let mut agg_matched = false;
        for agg_spec in aggregates {
            if agg_spec.starts_with(&format!("{fname}:")) {
                order_spec.push(format!("{agg_spec} {direction}"));
                agg_matched = true;
                break;
            }
        }
        if agg_matched {
            continue;
        }
        // Python: `field = self._fields.get(fname); if field and field.aggregator: ...`
        if let Some(field) = recs.class().field(fname) {
            if let Some(aggregator) = &field.aggregator {
                order_spec.push(format!("{fname}:{aggregator} {direction}"));
            }
        }
    }
    order_spec.extend(groupby);
    Ok(order_spec.join(", "))
}

odoo_orm::method! {
    /// `_get_read_group_order(dict_order, groupby, aggregates)` (models.py:840).
    pub async fn _get_read_group_order(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let dict_order: Object = p.get("dict_order", Object::new())?;
        let groupby: Vec<String> = p.get("groupby", Vec::new())?;
        let aggregates: Vec<String> = p.get("aggregates", Vec::new())?;
        p.done()?;
        let order = get_read_group_order(recs, &dict_order, &groupby, &aggregates).await?;
        Ok(Ret::Value(Value::from(order)))
    }
}

//
// formatted_read_group (models.py:1085)
//

/// `records.formatted_read_group(...)` as the Python code calls it: a dispatch
/// through the method chain, with the arguments in the signature order.
pub(crate) async fn formatted_read_group_dispatch(
    recs: &Records,
    domain: &Domain,
    groupby: &[String],
    aggregates: &[String],
    having: &[Value],
    offset: i64,
    limit: Option<i64>,
    order: Option<&str>,
) -> OdooResult<Vec<Value>> {
    let args = vec![
        domain_to_value(domain),
        Value::from_vec(groupby.iter().map(|g| Value::from(g.as_str())).collect::<Vec<_>>()),
        Value::from_vec(aggregates.iter().map(|a| Value::from(a.as_str())).collect::<Vec<_>>()),
        Value::from_vec(having.to_vec()),
        Value::Int(offset),
        limit.map(Value::Int).unwrap_or(Value::Null),
        order.map(Value::from).unwrap_or(Value::Null),
    ];
    let ret = recs.call("formatted_read_group", &args, &Object::new()).await?;
    let Ret::Value(value) = ret else {
        return Err(OdooError::internal("formatted_read_group() did not return a value"));
    };
    value
        .as_array()
        .cloned()
        .ok_or_else(|| OdooError::internal("formatted_read_group() did not return a list of dicts"))
}

odoo_orm::method! {
    /// `formatted_read_group(domain, groupby=(), aggregates=(), having=(),
    /// offset=0, limit=None, order=None)` (models.py:1085): `_read_group` with
    /// all the formatting needed by the webclient.
    pub async fn formatted_read_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let groupby: Vec<String> = p.get("groupby", Vec::new())?;
        let aggregates: Vec<String> = p.get("aggregates", Vec::new())?;
        let having: Vec<Value> = p.get("having", Vec::new())?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<i64> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        p.done()?;
        let domain = Domain::new(&domain)?;
        let groups = formatted_read_group_impl(recs, &domain, &groupby, &aggregates, &having, offset, limit, order.as_deref()).await?;
        Ok(Ret::Value(Value::from_vec(groups)))
    }
}

/// The body of `formatted_read_group` (models.py:1163-1197).
pub(crate) async fn formatted_read_group_impl(
    recs: &Records,
    domain: &Domain,
    groupby: &[String],
    aggregates: &[String],
    having: &[Value],
    offset: i64,
    limit: Option<i64>,
    order: Option<&str>,
) -> OdooResult<Vec<Value>> {
    // Python: `aggregates = tuple(agg.replace(':recordset', ':array_agg') for agg in aggregates)`
    let aggregates: Vec<String> = aggregates.iter().map(|agg| agg.replace(":recordset", ":array_agg")).collect();
    // Python: `if not order: order = ', '.join(groupby)`
    let order = match order {
        Some(order) if !order.is_empty() => order.to_string(),
        _ => groupby.join(", "),
    };
    // Python: `groups = self._read_group(domain, groupby, aggregates, having=having,
    //     offset=offset, limit=limit, order=order)`
    let groups = recs
        ._read_group(&domain_to_value(domain), groupby, &aggregates, having, offset, limit, Some(&order))
        .await?;

    // Note: group_expand is only done if the limit isn't reached and when the
    // offset == 0, to avoid inconsistency in the web client pager. The result
    // of the expansion is ditched when the limit is reached, to avoid returning
    // inconsistent results inside the length of web_read_group.
    let groups = if offset == 0 && limit.map_or(true, |limit| (groups.len() as i64) < limit) {
        // Python: `... and self._web_read_group_field_expand(groupby)`
        if web_read_group_field_expand(recs, groupby).await?.is_some() {
            // Python: `expand_groups = self._web_read_group_expand(domain, groups,
            //     groupby[0], aggregates, order)`
            let expand_groups = web_read_group_expand(recs, domain, &groups, &groupby[0], &aggregates, &order).await?;
            if limit.is_none() || (expand_groups.len() as i64) <= limit.unwrap_or_default() {
                expand_groups
            } else {
                groups
            }
        } else {
            groups
        }
    } else {
        groups
    };

    // Python: `fill_temporal = self.env.context.get('fill_temporal')`
    let fill_temporal = recs.env().context().get("fill_temporal").cloned();
    let fill_temporal_set = !groupby.is_empty()
        && fill_temporal
            .as_ref()
            .map(|value| value.is_truthy() || matches!(value, Value::Object(_)))
            .unwrap_or(false);
    let groups = if fill_temporal_set {
        if limit.is_some() || offset != 0 {
            // Python: `raise ValueError('You cannot used fill_temporal with a limit or an offset')`
            return Err(OdooError::internal("You cannot used fill_temporal with a limit or an offset"));
        }
        let (fill_from, fill_to, min_groups) = fill_temporal_kwargs(fill_temporal.as_ref())?;
        // Python: `groups = self._web_read_group_fill_temporal(groups, groupby,
        //     aggregates, **fill_temporal)`
        web_read_group_fill_temporal_dispatch(
            recs,
            groups,
            groupby,
            &aggregates,
            fill_from.as_deref(),
            fill_to.as_deref(),
            min_groups,
        )
        .await?
    } else {
        groups
    };

    // Python: `return self._web_read_group_format(groupby, aggregates, groups)`
    // — the formatter is ported in the second part of the Python file.
    let args = vec![
        Value::from_vec(groupby.iter().map(|g| Value::from(g.as_str())).collect::<Vec<_>>()),
        Value::from_vec(aggregates.iter().map(|a| Value::from(a.as_str())).collect::<Vec<_>>()),
        Value::from_vec(groups),
    ];
    let ret = recs.call("_web_read_group_format", &args, &Object::new()).await?;
    let Ret::Value(value) = ret else {
        return Err(OdooError::internal("_web_read_group_format() did not return a value"));
    };
    value
        .as_array()
        .cloned()
        .ok_or_else(|| OdooError::internal("_web_read_group_format() did not return a list of dicts"))
}

//
// formatted_read_grouping_sets (models.py:985)
//

odoo_orm::method! {
    /// `formatted_read_grouping_sets(domain, grouping_sets, aggregates=(),
    /// order=None)` (models.py:985): the multi-groupby version of
    /// `formatted_read_group`, aggregating several groupby specifications in a
    /// single SQL request.
    pub async fn formatted_read_grouping_sets(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        // Python: `grouping_sets = [tuple(groupby) for groupby in grouping_sets]`
        let grouping_sets: Vec<Value> = p.get("grouping_sets", Vec::new())?;
        let aggregates: Vec<String> = p.get("aggregates", Vec::new())?;
        let order: Option<String> = p.opt("order")?;
        p.done()?;
        let mut sets: Vec<Vec<String>> = Vec::with_capacity(grouping_sets.len());
        for groupby in grouping_sets {
            sets.push(Vec::<String>::from_value(&groupby)?);
        }
        let grouping_sets = sets;
        let groups_list = formatted_read_grouping_sets_impl(recs, &domain, &grouping_sets, &aggregates, order.as_deref()).await?;
        Ok(Ret::Value(Value::from_vec(
            groups_list.into_iter().map(Value::from_vec).collect::<Vec<_>>(),
        )))
    }
}

/// The body of `formatted_read_grouping_sets` (models.py:1056-1081).
pub(crate) async fn formatted_read_grouping_sets_impl(
    recs: &Records,
    domain: &Value,
    grouping_sets: &[Vec<String>],
    aggregates: &[String],
    order: Option<&str>,
) -> OdooResult<Vec<Vec<Value>>> {
    let aggregates: Vec<String> = aggregates.iter().map(|agg| agg.replace(":recordset", ":array_agg")).collect();
    // Python: `if not order: order = ', '.join(unique(spec for groupby in grouping_sets
    //     for spec in groupby))`
    let order = match order {
        Some(order) if !order.is_empty() => order.to_string(),
        _ => odoo_tools::misc::unique(grouping_sets.iter().flatten().cloned())
            .collect::<Vec<_>>()
            .join(", "),
    };
    // Python: `groups_list = self._read_grouping_sets(domain, grouping_sets, aggregates, order=order)`
    let mut groups_list = recs._read_grouping_sets(domain, grouping_sets, &aggregates, Some(&order)).await?;
    let domain = Domain::new(domain)?;

    // Python: `if self._web_read_group_field_expand(groupby): groups_list[i] =
    //     self._web_read_group_expand(domain, groups_list[i], groupby[0], aggregates, order)`
    for (groups_index, groupby) in grouping_sets.iter().enumerate() {
        if web_read_group_field_expand(recs, groupby).await?.is_some() {
            groups_list[groups_index] = web_read_group_expand(
                recs,
                &domain,
                &groups_list[groups_index],
                &groupby[0],
                &aggregates,
                &order,
            )
            .await?;
        }
    }

    // Python: the `fill_temporal` context key, per grouping set
    let fill_temporal = recs.env().context().get("fill_temporal").cloned();
    for (groups_index, groupby) in grouping_sets.iter().enumerate() {
        let fill_temporal_set = !groupby.is_empty()
            && fill_temporal
                .as_ref()
                .map(|value| value.is_truthy() || matches!(value, Value::Object(_)))
                .unwrap_or(false);
        if fill_temporal_set {
            let (fill_from, fill_to, min_groups) = fill_temporal_kwargs(fill_temporal.as_ref())?;
            groups_list[groups_index] = web_read_group_fill_temporal_dispatch(
                recs,
                std::mem::take(&mut groups_list[groups_index]),
                groupby,
                &aggregates,
                fill_from.as_deref(),
                fill_to.as_deref(),
                min_groups,
            )
            .await?;
        }
    }

    // Python: `return [self._web_read_group_format(groupby, aggregates, groups) for ...]`
    // — the formatter is ported in the second part of the Python file.
    let mut formatted = Vec::with_capacity(groups_list.len());
    for (groupby, groups) in grouping_sets.iter().zip(groups_list) {
        let args = vec![
            Value::from_vec(groupby.iter().map(|g| Value::from(g.as_str())).collect::<Vec<_>>()),
            Value::from_vec(aggregates.iter().map(|a| Value::from(a.as_str())).collect::<Vec<_>>()),
            Value::from_vec(groups),
        ];
        let ret = recs.call("_web_read_group_format", &args, &Object::new()).await?;
        let Ret::Value(value) = ret else {
            return Err(OdooError::internal("_web_read_group_format() did not return a value"));
        };
        let groups = value
            .as_array()
            .cloned()
            .ok_or_else(|| OdooError::internal("_web_read_group_format() did not return a list of dicts"))?;
        formatted.push(groups);
    }
    Ok(formatted)
}

//
// _formatted_read_group_with_length (models.py:798)
//

/// The body of `_formatted_read_group_with_length`: the groups and the total
/// number of groups matching the domain (a second `_read_group` when the
/// limit is reached).
pub(crate) async fn formatted_read_group_with_length(
    recs: &Records,
    domain: &Domain,
    groupby: &[String],
    aggregates: &[String],
    offset: i64,
    limit: Option<i64>,
    order: Option<&str>,
) -> OdooResult<(Vec<Value>, i64)> {
    // Python: `groups = self.formatted_read_group(domain, groupby, aggregates,
    //     offset=offset, limit=limit, order=order)`
    let groups = formatted_read_group_dispatch(recs, domain, groupby, aggregates, &[], offset, limit, order).await?;
    let length = if groups.is_empty() {
        0
    } else if limit.map_or(false, |limit| limit != 0 && groups.len() as i64 == limit) {
        // Python: `length = limit + len(self._read_group(domain, groupby=groupby, offset=limit))`
        let limit = limit.unwrap_or_default();
        limit
            + recs
                ._read_group(&domain_to_value(domain), groupby, &[], &[], limit, None, None)
                .await?
                .len() as i64
    } else {
        groups.len() as i64 + offset
    };
    Ok((groups, length))
}

/// `records._formatted_read_group_with_length(...)` as the Python code calls
/// it: a dispatch through the method chain.
pub(crate) async fn formatted_read_group_with_length_dispatch(
    recs: &Records,
    domain: &Domain,
    groupby: &[String],
    aggregates: &[String],
    offset: i64,
    limit: Option<i64>,
    order: Option<&str>,
) -> OdooResult<(Vec<Value>, i64)> {
    let args = vec![
        domain_to_value(domain),
        Value::from_vec(groupby.iter().map(|g| Value::from(g.as_str())).collect::<Vec<_>>()),
        Value::from_vec(aggregates.iter().map(|a| Value::from(a.as_str())).collect::<Vec<_>>()),
        Value::Int(offset),
        limit.map(Value::Int).unwrap_or(Value::Null),
        order.map(Value::from).unwrap_or(Value::Null),
    ];
    let ret = recs.call("_formatted_read_group_with_length", &args, &Object::new()).await?;
    let Ret::Value(Value::Tuple(parts)) = ret else {
        return Err(OdooError::internal("_formatted_read_group_with_length() did not return a pair"));
    };
    let mut parts = parts.into_iter();
    let groups = parts
        .next()
        .and_then(|value| value.as_array().cloned())
        .ok_or_else(|| OdooError::internal("_formatted_read_group_with_length() returned no groups"))?;
    let length = parts
        .next()
        .and_then(|value| value.as_i64())
        .ok_or_else(|| OdooError::internal("_formatted_read_group_with_length() returned no length"))?;
    Ok((groups, length))
}

odoo_orm::method! {
    /// `_formatted_read_group_with_length(domain, groupby, aggregates, offset=0,
    /// limit=None, order=None)` (models.py:798).
    pub async fn _formatted_read_group_with_length(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let groupby: Vec<String> = p.get("groupby", Vec::new())?;
        let aggregates: Vec<String> = p.get("aggregates", Vec::new())?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<i64> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        p.done()?;
        let domain = Domain::new(&domain)?;
        let (groups, length) = formatted_read_group_with_length(recs, &domain, &groupby, &aggregates, offset, limit, order.as_deref()).await?;
        Ok(Ret::Value(Value::Tuple(vec![Value::from_vec(groups), Value::Int(length)])))
    }
}

//
// web_read_group (models.py:630)
//

odoo_orm::method! {
    /// `web_read_group(domain, groupby, aggregates=(), limit=None, offset=0,
    /// order=None, *, auto_unfold=False, opening_info=None,
    /// unfold_read_specification=None, unfold_read_default_limit=80,
    /// groupby_read_specification=None)` (models.py:630): the primary method
    /// for loading grouped data in list and kanban views.
    pub async fn web_read_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        // Python: `assert isinstance(groupby, (list, tuple))` — the typed
        // binding refuses anything else
        let groupby: Vec<String> = p.get("groupby", Vec::new())?;
        let aggregates: Vec<String> = p.get("aggregates", Vec::new())?;
        let limit: Option<i64> = p.opt("limit")?;
        let offset: i64 = p.get("offset", 0)?;
        let order: Option<String> = p.opt("order")?;
        let auto_unfold: bool = p.get("auto_unfold", false)?;
        let opening_info: Option<Vec<Value>> = p.opt("opening_info")?;
        let unfold_read_specification: Option<Object> = p.opt("unfold_read_specification")?;
        let unfold_read_default_limit: Option<i64> = p.get("unfold_read_default_limit", Some(80))?;
        let groupby_read_specification: Option<Object> = p.opt("groupby_read_specification")?;
        p.done()?;
        let result = web_read_group_impl(
            recs,
            &domain,
            &groupby,
            &aggregates,
            limit,
            offset,
            order.as_deref(),
            auto_unfold,
            opening_info.as_deref(),
            unfold_read_specification.as_ref(),
            unfold_read_default_limit,
            groupby_read_specification.as_ref(),
        )
        .await?;
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The body of `web_read_group` (models.py:697-796).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn web_read_group_impl(
    recs: &Records,
    domain_value: &Value,
    groupby: &[String],
    aggregates: &[String],
    limit: Option<i64>,
    offset: i64,
    order: Option<&str>,
    auto_unfold: bool,
    opening_info: Option<&[Value]>,
    unfold_read_specification: Option<&Object>,
    unfold_read_default_limit: Option<i64>,
    groupby_read_specification: Option<&Object>,
) -> OdooResult<Object> {
    // Python: `if not groupby: raise ValueError(self.env._("Need at least one item to groupby"))`
    if groupby.is_empty() {
        return Err(OdooError::internal("Need at least one item to groupby"));
    }
    // Python: `if '__count' not in aggregates: aggregates.append('__count')` — used
    // for computing the length of sublevel groups
    let mut aggregates = aggregates.to_vec();
    if !aggregates.iter().any(|agg| agg == "__count") {
        aggregates.push("__count".to_string());
    }

    // If the domain contains a condition on the active field, we need to
    // disable the active test to ensure that we can read all records, including
    // inactive ones.
    let mut domain = Domain::new(domain_value)?;
    if let Some(active_name) = recs.class().active_name() {
        // Python: `any(cond.field_expr == self._active_name for cond in domain.iter_conditions())`
        // — the port walks the legacy form: the conditions are the
        // `[field_expr, operator, value]` triples
        let has_active_condition = domain
            .iter_legacy()
            .iter()
            .any(|item| item.as_slice().and_then(|parts| parts.first()).and_then(Value::as_str) == Some(active_name));
        if has_active_condition {
            domain = domain.and_(Domain::condition(
                active_name,
                "in",
                Value::from_vec(vec![Value::Bool(true), Value::Bool(false)]),
            ));
        }
    }
    let domain = domain.optimize(recs).await?;

    // Python: the dict helping to create an order compatible with `_read_group`
    // and with the record search
    let dict_order = parse_web_read_group_order(order)?;

    // First level of grouping
    // Python: `first_groupby = [groupby[0]]`
    //         `read_group_order = self._get_read_group_order(dict_order, first_groupby, aggregates)`
    let first_groupby = vec![groupby[0].clone()];
    let read_group_order = get_read_group_order(recs, &dict_order, &first_groupby, &aggregates).await?;

    // Python: `groups, length = self.with_context(formatted_display_name=True).
    //     _formatted_read_group_with_length(domain, first_groupby, aggregates,
    //     offset=offset, limit=limit, order=read_group_order)`
    let (mut groups, length) = formatted_read_group_with_length_dispatch(
        &recs.with_context(vals! {"formatted_display_name": true}),
        &domain,
        &first_groupby,
        &aggregates,
        offset,
        limit,
        Some(&read_group_order),
    )
    .await?;

    // Open sublevel of grouping (list) and get all subgroup to open into records.
    let mut records_opening_info: Vec<OpeningInfo> = Vec::new();
    open_groups(
        recs,
        &mut records_opening_info,
        &mut groups,
        &[],
        &domain,
        groupby,
        &aggregates,
        &dict_order,
        auto_unfold,
        opening_info,
        unfold_read_default_limit,
        opening_info,
        &Domain::true_(),
    )
    .await?;

    // Open last level of grouping, meaning read records of groups
    if !records_opening_info.is_empty() {
        // Python: the order of the record search: the dict order (minus the
        // groupby terms, already unique for each group), then `self._order`
        let mut order_specs: Vec<String> = Vec::new();
        for (fname, direction) in &dict_order {
            let direction = direction.as_str().unwrap_or_default();
            if fname == "__count" || groupby.iter().any(|spec| spec == fname) {
                continue;
            }
            order_specs.push(format!("{fname} {direction}"));
        }
        for order_part in recs.class().order().split(',') {
            let fname = order_part.trim().splitn(2, ' ').next().unwrap_or_default();
            if !dict_order.contains_key(fname) && !groupby.iter().any(|spec| spec == fname) {
                order_specs.push(order_part.to_string());
            }
        }
        let order_searches = order_specs.join(", ");
        let mut recordset_groups: Vec<Records> = Vec::with_capacity(records_opening_info.len());
        for opening in &records_opening_info {
            // Python: `self.search(domain & sub_search['domain'], order=..., limit=...,
            //     offset=...) if sub_search['group']['__count'] else self.browse()`
            let group = group_at_ref(groups.as_slice(), &opening.group_path)?;
            let has_records = group.get("__count").map(Value::is_truthy).unwrap_or(false);
            if has_records {
                let full_domain = domain.clone().and_(opening.domain.clone());
                recordset_groups.push(
                    recs
                        .search(&domain_to_value(&full_domain), opening.offset, opening.limit, Some(&order_searches))
                        .await?,
                );
            } else {
                recordset_groups.push(recs.browse(()));
            }
        }
        // Python: `all_records = self.browse().union(recordset_groups)`
        let all_records = recs.browse(()).union(recordset_groups.iter().cloned())?;
        // Python: `record_mapped = dict(zip(all_records._ids,
        //     all_records.web_read(unfold_read_specification or {}), strict=True))`
        let spec = unfold_read_specification.cloned().unwrap_or_default();
        let rows = web_read_dispatch(&all_records, spec).await?;
        let mut record_mapped = Object::new();
        for (id, row) in all_records.ids().iter().zip(rows) {
            record_mapped.insert(id_key(&id.to_value()), Value::Object(row));
        }
        for (opening, records) in records_opening_info.iter().zip(&recordset_groups) {
            // Python: `opening['group']['__records'] = [record_mapped[record_id]
            //     for record_id in records._ids]`
            let mut rows: Vec<Value> = Vec::new();
            for id in records.ids() {
                let row = record_mapped.get(&id_key(&id.to_value())).ok_or_else(|| {
                    OdooError::internal(format!("KeyError: {}", id_key(&id.to_value())))
                })?;
                rows.push(row.clone());
            }
            group_at_mut(groups.as_mut_slice(), &opening.group_path)?
                .insert("__records".to_string(), Value::from_vec(rows));
        }
    }

    // Read additional info of grouped field record and add it to specific groups
    add_groupby_values(recs, groupby_read_specification, groupby, &mut groups).await?;

    Ok(vals! {"groups": Value::from_vec(groups), "length": length})
}

//
// _open_groups (models.py:867)
//

/// One entry of the `records_opening_info` of `web_read_group`: a group to
/// read the records of. Python holds a reference to the group dict; the port
/// holds the path of the group in the groups tree (`group_path`).
pub(crate) struct OpeningInfo {
    /// Python: `sub_search['domain']` — the domain of the group.
    pub domain: Domain,
    /// Python: `sub_search['limit']`.
    pub limit: Option<i64>,
    /// Python: `sub_search['offset']`.
    pub offset: i64,
    /// Python: `sub_search['group']` — the indexes of the group dict at each
    /// level of the groups tree.
    pub group_path: Vec<usize>,
}

/// The group dict at ``path`` in the groups tree (Python: the reference held
/// by an opening info entry).
fn group_at_ref<'a>(groups: &'a [Value], path: &[usize]) -> OdooResult<&'a Object> {
    let Some((first, rest)) = path.split_first() else {
        return Err(OdooError::internal("an opening info entry has no group path"));
    };
    let mut object = groups
        .get(*first)
        .ok_or_else(|| OdooError::internal("the group path of an opening info is out of range"))?
        .as_object()
        .ok_or_else(|| OdooError::internal("a group must be a dict"))?;
    for index in rest {
        let subgroups = object
            .get("__groups")
            .ok_or_else(|| OdooError::internal("KeyError: '__groups'"))?
            .as_object()
            .ok_or_else(|| OdooError::internal("'__groups' must be a dict"))?
            .get("groups")
            .ok_or_else(|| OdooError::internal("KeyError: 'groups'"))?
            .as_array()
            .ok_or_else(|| OdooError::internal("'__groups.groups' must be a list"))?;
        object = subgroups
            .get(*index)
            .ok_or_else(|| OdooError::internal("the group path of an opening info is out of range"))?
            .as_object()
            .ok_or_else(|| OdooError::internal("a group must be a dict"))?;
    }
    Ok(object)
}

/// The group dict at ``path`` in the groups tree, mutable.
fn group_at_mut<'a>(groups: &'a mut [Value], path: &[usize]) -> OdooResult<&'a mut Object> {
    let Some((first, rest)) = path.split_first() else {
        return Err(OdooError::internal("an opening info entry has no group path"));
    };
    let mut object = groups
        .get_mut(*first)
        .ok_or_else(|| OdooError::internal("the group path of an opening info is out of range"))?
        .as_object_mut()
        .ok_or_else(|| OdooError::internal("a group must be a dict"))?;
    for index in rest {
        let subgroups = object
            .get_mut("__groups")
            .ok_or_else(|| OdooError::internal("KeyError: '__groups'"))?
            .as_object_mut()
            .ok_or_else(|| OdooError::internal("'__groups' must be a dict"))?
            .get_mut("groups")
            .ok_or_else(|| OdooError::internal("KeyError: 'groups'"))?
            .as_array_mut()
            .ok_or_else(|| OdooError::internal("'__groups.groups' must be a list"))?;
        object = subgroups
            .get_mut(*index)
            .ok_or_else(|| OdooError::internal("the group path of an opening info is out of range"))?
            .as_object_mut()
            .ok_or_else(|| OdooError::internal("a group must be a dict"))?;
    }
    Ok(object)
}

/// The body of `_open_groups` (models.py:896-981): walk the groups, unfold the
/// ones the client asked for (or the first ones when `auto_unfold`), and
/// collect the last-level groups whose records must be read.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn open_groups(
    recs: &Records,
    records_opening_info: &mut Vec<OpeningInfo>,
    groups: &mut Vec<Value>,
    path: &[usize],
    domain: &Domain,
    groupby: &[String],
    aggregates: &[String],
    dict_order: &Object,
    auto_unfold: bool,
    opening_info: Option<&[Value]>,
    unfold_read_default_limit: Option<i64>,
    parent_opening_info: Option<&[Value]>,
    parent_group_domain: &Domain,
) -> OdooResult<()> {
    // Python: `max_number_opened_group = self.env.context.get('max_number_opened_groups')
    //     or MAX_NUMBER_OPENED_GROUPS`
    let max_number_opened_group = recs
        .env()
        .context()
        .get("max_number_opened_groups")
        .and_then(Value::to_i64)
        .filter(|count| *count != 0)
        .unwrap_or(MAX_NUMBER_OPENED_GROUPS);
    // Python: `parent_opening_info_dict = {info_opening['value']: info_opening
    //     for info_opening in parent_opening_info or ()}`
    let mut parent_opening_info_dict = Object::new();
    for info in parent_opening_info.unwrap_or_default() {
        if let Some(value) = info.get("value") {
            parent_opening_info_dict.insert(id_key(value), info.clone());
        }
    }
    // Python: `groupby_spec = groupby[0]`
    //         `field = self._fields[groupby_spec.split(':')[0].split('.')[0]]`
    let groupby_spec = &groupby[0];
    let spec_field_name = groupby_spec
        .split(':')
        .next()
        .unwrap_or_default()
        .split('.')
        .next()
        .unwrap_or_default();
    let field = recs.class().get_field(spec_field_name)?.clone();
    let mut nb_opened_group: i64 = 0;

    let last_level = groupby.len() == 1;
    // Python: `if not last_level: read_group_order = self._get_read_group_order(
    //     dict_order, [groupby[1]], aggregates)`
    let read_group_order = if !last_level {
        Some(get_read_group_order(recs, dict_order, &groupby[1..2], aggregates).await?)
    } else {
        None
    };

    for index in 0..groups.len() {
        let group = groups[index]
            .as_object_mut()
            .ok_or_else(|| OdooError::internal("a group must be a dict"))?;
        // Remove __fold information, no need for the webclient: the group is
        // unfolded if __groups/__records exists.
        // Python: `fold_info = '__fold' in group; fold = group.pop('__fold', False)`
        let fold_info = group.contains_key("__fold");
        let fold = group.shift_remove("__fold").unwrap_or(Value::Bool(false));
        // Python: `groupby_value = group[groupby_spec]`
        //         `raw_groupby_value = groupby_value[0] if isinstance(groupby_value, tuple) else groupby_value`
        let groupby_value = group
            .get(groupby_spec)
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("KeyError: {groupby_spec:?}")))?;
        let raw_groupby_value = raw_groupby_value(&groupby_value).clone();

        let mut limit = unfold_read_default_limit;
        let mut offset: i64 = 0;
        let mut progressbar_domain: Option<Value> = None;
        let mut subgroup_opening_info: Option<Vec<Value>> = None;

        let matched_opening_info = !opening_info.unwrap_or_default().is_empty()
            && parent_opening_info_dict.contains_key(&id_key(&raw_groupby_value));
        if matched_opening_info {
            let group_info = &parent_opening_info_dict[&id_key(&raw_groupby_value)];
            if group_info.get("folded").map(Value::is_truthy).unwrap_or(false) {
                continue;
            }
            limit = group_info.get("limit").and_then(Value::to_i64);
            offset = group_info.get("offset").and_then(Value::to_i64).unwrap_or(0);
            progressbar_domain = group_info.get("progressbar_domain").cloned().filter(Value::is_truthy);
            subgroup_opening_info = match group_info.get("groups") {
                Some(groups) if groups.is_truthy() => {
                    let groups = groups
                        .as_array()
                        .ok_or_else(|| OdooError::internal("the 'groups' of an opening info must be a list"))?;
                    Some(groups.to_vec())
                }
                _ => None,
            };
        } else if (!auto_unfold && !fold_info)
            || nb_opened_group >= max_number_opened_group
            || fold.is_truthy()
            // Empty recordset is folded by default
            || (field.ty.is_relational() && !groupby_value.is_truthy())
        {
            // Auto fold/unfold
            continue;
        }

        // => Open group
        nb_opened_group += 1;
        let mut child_path = path.to_vec();
        child_path.push(index);
        if last_level {
            // Open records
            // Python: `records_domain = parent_group_domain & Domain(group['__extra_domain'])`
            let extra_domain = group
                .get("__extra_domain")
                .ok_or_else(|| OdooError::internal("KeyError: '__extra_domain'"))?
                .clone();
            let mut records_domain = parent_group_domain.clone().and_(Domain::new(&extra_domain)?);
            // when we click on a part of the progress bar, we force a domain for
            // a specific open column/group; we want to keep it for the next reload
            if let Some(progressbar_domain) = &progressbar_domain {
                records_domain = records_domain.and_(Domain::new(progressbar_domain)?);
            }
            // Simulate the same behavior than in relational_model.js: if the
            // offset is bigger than the number of records (a record has been
            // deleted), reset the offset to 0 and update the webclient too.
            // Python: `if offset and offset >= group['__count']: group['__offset'] = offset = 0`
            let count = group.get("__count").and_then(Value::to_i64).unwrap_or_default();
            if offset != 0 && offset >= count {
                offset = 0;
                group.insert("__offset".to_string(), Value::Int(0));
            }
            records_opening_info.push(OpeningInfo { domain: records_domain, limit, offset, group_path: child_path });
        } else {
            // Open subgroups
            // Python: `subgroup_domain = parent_group_domain; if group['__extra_domain']:
            //     subgroup_domain &= Domain(group['__extra_domain'])`
            let mut subgroup_domain = parent_group_domain.clone();
            let extra_domain = group
                .get("__extra_domain")
                .ok_or_else(|| OdooError::internal("KeyError: '__extra_domain'"))?
                .clone();
            if extra_domain.is_truthy() {
                subgroup_domain = subgroup_domain.and_(Domain::new(&extra_domain)?);
            }
            // That's not optimal but hard to batch because of limit/offset.
            // Python: `subgroups, length = self._formatted_read_group_with_length(
            //     domain=(subgroup_domain & domain), groupby=[groupby[1]],
            //     aggregates=aggregates, offset=offset, limit=limit, order=read_group_order)`
            let (mut subgroups, length) = formatted_read_group_with_length_dispatch(
                recs,
                &subgroup_domain.clone().and_(domain.clone()),
                &groupby[1..2],
                aggregates,
                offset,
                limit,
                read_group_order.as_deref(),
            )
            .await?;
            // Python recurses on the list stored in `group['__groups']` — the
            // port recurses on the owned list, then stores it; the result is the
            // same tree.
            Box::pin(open_groups(
                recs,
                records_opening_info,
                &mut subgroups,
                &child_path,
                domain,
                &groupby[1..],
                aggregates,
                dict_order,
                false,
                opening_info,
                unfold_read_default_limit,
                subgroup_opening_info.as_deref(),
                &subgroup_domain,
            ))
            .await?;
            group.insert(
                "__groups".to_string(),
                Value::Object(vals! {"groups": Value::from_vec(subgroups), "length": length}),
            );
        }
    }
    Ok(())
}

odoo_orm::method! {
    /// `_open_groups(*, records_opening_info, groups, domain, groupby,
    /// aggregates, dict_order, auto_unfold, opening_info,
    /// unfold_read_default_limit, parent_opening_info, parent_group_domain)`
    /// (models.py:867). The registered form takes and returns the
    /// `records_opening_info` and `groups` lists as values (Python mutates
    /// them in place); an opening entry carries its ``domain`` in the legacy
    /// list form and the position of its group as ``group_path``.
    #[allow(clippy::too_many_arguments)]
    pub async fn _open_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let records_opening_info: Vec<Value> = p.get("records_opening_info", Vec::new())?;
        let mut groups: Vec<Value> = p.get("groups", Vec::new())?;
        let domain: Value = p.get("domain", v!([]))?;
        let groupby: Vec<String> = p.get("groupby", Vec::new())?;
        let aggregates: Vec<String> = p.get("aggregates", Vec::new())?;
        let dict_order: Object = p.get("dict_order", Object::new())?;
        let auto_unfold: bool = p.get("auto_unfold", false)?;
        let opening_info: Option<Vec<Value>> = p.opt("opening_info")?;
        let unfold_read_default_limit: Option<i64> = p.opt("unfold_read_default_limit")?;
        let parent_opening_info: Option<Vec<Value>> = p.opt("parent_opening_info")?;
        let parent_group_domain: Value = p.get("parent_group_domain", v!([]))?;
        p.done()?;

        let mut openings: Vec<OpeningInfo> = Vec::with_capacity(records_opening_info.len());
        for entry in &records_opening_info {
            let domain = entry.get("domain").cloned().unwrap_or(Value::Null);
            openings.push(OpeningInfo {
                domain: Domain::new(&domain)?,
                limit: entry.get("limit").and_then(Value::to_i64),
                offset: entry.get("offset").and_then(Value::to_i64).unwrap_or(0),
                group_path: entry
                    .get("group_path")
                    .and_then(Value::as_array)
                    .map(|path| path.iter().filter_map(Value::to_i64).map(|index| index as usize).collect())
                    .unwrap_or_default(),
            });
        }
        open_groups(
            recs,
            &mut openings,
            &mut groups,
            &[],
            &Domain::new(&domain)?,
            &groupby,
            &aggregates,
            &dict_order,
            auto_unfold,
            opening_info.as_deref(),
            unfold_read_default_limit,
            parent_opening_info.as_deref(),
            &Domain::new(&parent_group_domain)?,
        )
        .await?;
        // the openings, back in the value shape
        let mut result: Vec<Value> = Vec::with_capacity(openings.len());
        for opening in openings {
            let mut entry = Object::new();
            entry.insert("domain".to_string(), domain_to_value(&opening.domain));
            entry.insert("limit".to_string(), opening.limit.map(Value::Int).unwrap_or(Value::Null));
            entry.insert("offset".to_string(), Value::Int(opening.offset));
            entry.insert(
                "group_path".to_string(),
                Value::from_vec(opening.group_path.iter().map(|index| Value::Int(*index as i64)).collect::<Vec<_>>()),
            );
            result.push(Value::Object(entry));
        }
        Ok(Ret::Value(v!([
            Value::from_vec(result),
            Value::from_vec(groups),
        ])))
    }
}

//
// _add_groupby_values (models.py:815)
//

/// The body of `_add_groupby_values` (models.py:816-838): read extra info of
/// the records the groups are grouped on, and descend the `__groups` tree.
pub(crate) async fn add_groupby_values(
    recs: &Records,
    groupby_read_specification: Option<&Object>,
    groupby: &[String],
    current_groups: &mut Vec<Value>,
) -> OdooResult<()> {
    let Some(specification) = groupby_read_specification else {
        // Python: `if not groupby_read_specification or ...isdisjoint(groupby): return`
        return Ok(());
    };
    if groupby.iter().all(|spec| !specification.contains_key(spec)) {
        return Ok(());
    }

    for groupby_spec in groupby {
        if let Some(read_spec) = specification.get(groupby_spec).and_then(Value::as_object) {
            // Python: `relational_field = self._fields[groupby_spec]`
            //         `assert relational_field.comodel_name, "We can only read extra info from a relational field"`
            let field = recs.class().get_field(groupby_spec)?.clone();
            let comodel = field
                .comodel()
                .ok_or_else(|| OdooError::internal("We can only read extra info from a relational field"))?
                .to_string();
            // Python: `group_ids = [id_label[0] for group in current_groups
            //     if (id_label := group[groupby_spec])]`
            let mut group_ids: Vec<Id> = Vec::new();
            for group in current_groups.iter() {
                let id_label = group
                    .get(groupby_spec)
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {groupby_spec:?}")))?;
                if id_label.is_truthy() {
                    let id = id_label
                        .idx(0)
                        .ok_or_else(|| OdooError::internal(format!("the group value of {groupby_spec:?} must be a pair")))?;
                    group_ids.push(Id::from_value(id)?);
                }
            }
            // Python: `records = self.env[relational_field.comodel_name].browse(group_ids)`
            //         `result_read = records.web_read(groupby_read_specification[groupby_spec])`
            let records = recs.env().model(&comodel).browse(group_ids);
            let result_read = web_read_dispatch(&records, read_spec.clone()).await?;
            // Python: `result_read_map = dict(zip(records._ids, result_read, strict=True))`
            let mut result_read_map = Object::new();
            for (id, row) in records.ids().iter().zip(result_read) {
                result_read_map.insert(id_key(&id.to_value()), Value::Object(row));
            }
            for group in current_groups.iter_mut() {
                let group = group
                    .as_object_mut()
                    .ok_or_else(|| OdooError::internal("a group must be a dict"))?;
                let id_label = group
                    .get(groupby_spec)
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {groupby_spec:?}")))?
                    .clone();
                // Python: `group['__values'] = result_read_map[id_label[0]] if id_label else {'id': False}`
                let value = if id_label.is_truthy() {
                    let id = id_label
                        .idx(0)
                        .ok_or_else(|| OdooError::internal(format!("the group value of {groupby_spec:?} must be a pair")))?;
                    let key = id_key(id);
                    result_read_map
                        .get(&key)
                        .cloned()
                        .ok_or_else(|| OdooError::internal(format!("KeyError: {key}")))?
                } else {
                    Value::Object(vals! {"id": false})
                };
                group.insert("__values".to_string(), value);
            }
        }
        // Python: `current_groups = [subgroup for group in current_groups
        //     for subgroup in group.get('__groups', {}).get('groups', ())]`
        let mut next_level: Vec<Value> = Vec::new();
        for group in current_groups.iter() {
            if let Some(subgroups) = group.get("__groups") {
                let subgroups = subgroups
                    .as_object()
                    .ok_or_else(|| OdooError::internal("'__groups' must be a dict"))?;
                if let Some(groups) = subgroups.get("groups").and_then(Value::as_array) {
                    next_level.extend(groups.iter().cloned());
                }
            }
        }
        *current_groups = next_level;
    }
    Ok(())
}

odoo_orm::method! {
    /// `_add_groupby_values(groupby_read_specification, groupby, current_groups)`
    /// (models.py:815). The registered form takes and returns the
    /// `current_groups` list as a value (Python mutates it in place).
    pub async fn _add_groupby_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let groupby_read_specification: Option<Object> = p.opt("groupby_read_specification")?;
        let groupby: Vec<String> = p.get("groupby", Vec::new())?;
        let mut current_groups: Vec<Value> = p.get("current_groups", Vec::new())?;
        p.done()?;
        add_groupby_values(recs, groupby_read_specification.as_ref(), &groupby, &mut current_groups).await?;
        Ok(Ret::Value(Value::from_vec(current_groups)))
    }
}

//
// _web_read_group_field_expand (models.py:1199)
//

/// The body of `_web_read_group_field_expand`: the field that should be
/// expanded, or `None`.
pub(crate) async fn web_read_group_field_expand(recs: &Records, groupby: &[String]) -> OdooResult<Option<FieldDef>> {
    // Python: `if len(groupby) == 1 and self.env.context.get('read_group_expand')
    //     and '.' not in groupby[0]
    //     and (field := self._fields[groupby[0].split(':')[0]]) and field.group_expand`
    if groupby.len() != 1 {
        return Ok(None);
    }
    if !recs
        .env()
        .context()
        .get("read_group_expand")
        .map(Value::is_truthy)
        .unwrap_or(false)
    {
        return Ok(None);
    }
    if groupby[0].contains('.') {
        return Ok(None);
    }
    let field_name = groupby[0].split(':').next().unwrap_or_default();
    let field = recs.class().get_field(field_name)?.clone();
    // Python: `and field.group_expand`
    Ok(field.has_group_expand().then_some(field))
}

odoo_orm::method! {
    /// `_web_read_group_field_expand(groupby)` (models.py:1199). The registered
    /// form answers with the field *name* (or null), a `FieldDef` cannot
    /// travel in a `Ret`.
    pub async fn _web_read_group_field_expand(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let groupby: Vec<String> = p.get("groupby", Vec::new())?;
        p.done()?;
        let field = web_read_group_field_expand(recs, &groupby).await?;
        Ok(Ret::Value(field.map(|field| Value::from(field.name.as_str())).unwrap_or(Value::Null)))
    }
}

//
// _web_read_group_expand (models.py:1211)
//

/// `_web_read_group_expand(domain, groups, groupby_spec, aggregates, order)`
/// (models.py:1211): expand the result of `_read_group` for the webclient to
/// show empty groups for some view types (e.g. empty column for kanban view).
/// Not registered (its result holds values that cannot travel in a `Ret`).
/// The group values of a relational field are ids, before and after the
/// expansion (Python turns them into records with `with_prefetch`, which the
/// port's recordsets, built from ids when read, do not need).
pub(crate) async fn web_read_group_expand(
    recs: &Records,
    domain: &Domain,
    groups: &[Value],
    groupby_spec: &str,
    aggregates: &[String],
    order: &str,
) -> OdooResult<Vec<Value>> {
    // Python: `field_name = groupby_spec.split('.')[0].split(':')[0]`
    let field_name = groupby_spec
        .split('.')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default();
    let field = recs.class().get_field(field_name)?.clone();

    // Python: `values = [group_value for group_value, *__ in groups if group_value]`
    let values: Vec<Value> = groups
        .iter()
        .filter_map(|group| group.idx(0).cloned())
        .filter(|value| value.is_truthy())
        .collect();

    // Python:
    // ```
    // if field.relational:
    //     values = self.env[field.comodel_name].browse(value.id for value in values)
    //     expand_values = field.determine_group_expand(self, values, domain)
    //     all_record_ids = tuple(unique(expand_values._ids + values._ids))
    // else:
    //     expand_values = field.determine_group_expand(self, values, domain)
    // ```
    // (`all_record_ids` only feeds the `with_prefetch` of the result below.)
    let expanded = if field.ty.is_relational() {
        let ids = values.iter().map(Id::from_value).collect::<OdooResult<Vec<_>>>()?;
        let comodel = recs.model(field.comodel().unwrap_or_default());
        determine_group_expand(&field, recs, GroupValues::Records(comodel.browse(ids)), domain).await?
    } else {
        determine_group_expand(&field, recs, GroupValues::Values(values), domain).await?
    };
    let mut expand_values: Vec<Value> = match expanded {
        ExpandedGroups::Records(groups) => groups.ids().iter().map(Id::to_value).collect(),
        ExpandedGroups::Values(values) => values,
    };

    // Python: `if (groupby_spec + ' desc') in order.lower(): expand_values = reversed(expand_values)`
    if order.to_lowercase().contains(&format!("{groupby_spec} desc")) {
        expand_values.reverse();
    }

    // Python: `empty_aggregates = tuple(self._read_group_empty_value(spec) for spec in aggregates)`
    let mut empty_aggregates = Vec::with_capacity(aggregates.len());
    for spec in aggregates {
        empty_aggregates.push(recs._read_group_empty_value(spec).await?);
    }

    // Python: `result = dict.fromkeys(expand_values, empty_aggregates)` — the
    // expanded groups in order, without duplicates, with the empty aggregates
    let mut result: Vec<(Value, Vec<Value>)> = Vec::with_capacity(expand_values.len());
    for value in expand_values {
        if !result.iter().any(|(key, _)| *key == value) {
            result.push((value, empty_aggregates.clone()));
        }
    }

    // Python: `result.update({group_value: aggregate_values for group_value, *aggregate_values in groups})`
    // — a found group takes the place of its expanded counterpart (same key,
    // same position); a group the expansion did not list is appended
    for group in groups {
        let items = group.as_slice().unwrap_or(&[]);
        let (Some(group_value), aggregate_values) = (items.first(), &items[1..]) else {
            continue;
        };
        if let Some(entry) = result.iter_mut().find(|(key, _)| key == group_value) {
            entry.1 = aggregate_values.to_vec();
        } else {
            result.push((group_value.clone(), aggregate_values.to_vec()));
        }
    }

    // Python: `return [(value, *aggregate_values) for value, aggregate_values in result.items()]`
    Ok(result
        .into_iter()
        .map(|(value, aggregate_values)| {
            let mut row = Vec::with_capacity(aggregate_values.len() + 1);
            row.push(value);
            row.extend(aggregate_values);
            Value::Tuple(row)
        })
        .collect())
}

//
// _web_read_group_fill_temporal (models.py:1253)
//

/// The body of `_web_read_group_fill_temporal` (models.py:1339-1411): fill the
/// date/datetime holes of the first groupby.
pub(crate) async fn web_read_group_fill_temporal_impl(
    recs: &Records,
    groups: Vec<Value>,
    groupby: &[String],
    aggregates: &[String],
    fill_from: Option<&str>,
    fill_to: Option<&str>,
    min_groups: i64,
) -> OdooResult<Vec<Value>> {
    // Python: `field_name = groupby_name.split(':')[0].split(".")[0]`
    let groupby_name = &groupby[0];
    let field_name = groupby_name
        .split(':')
        .next()
        .unwrap_or_default()
        .split('.')
        .next()
        .unwrap_or_default();
    let field = recs.class().get_field(field_name)?.clone();
    let is_temporal = matches!(field.ty, FieldType::Date | FieldType::Datetime)
        || (field.ty == FieldType::Properties && groupby_name.contains(':'));
    if !is_temporal {
        return Ok(groups);
    }
    // Python: `granularity = groupby_name.split(':')[1]` — an IndexError
    // without a granularity
    let granularity = groupby_name
        .split(':')
        .nth(1)
        .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?
        .to_string();
    // Python: `days_offset = 0`, set for the week granularity below
    let mut days_offset: i64 = 0;
    if granularity == "week" {
        // Python: `first_week_day = int(get_lang(self.env).week_start) - 1`
        //         `days_offset = first_week_day and 7 - first_week_day`
        // `shared::lang_week_start` resolves the language through
        // `res.lang.get_installed` / `._get_data` (the port of misc.get_lang).
        let first_week_day = crate::models::base_2::shared::lang_week_start(recs).await? as i64;
        days_offset = if first_week_day != 0 { 7 - first_week_day } else { 0 };
    }
    if field.ty == FieldType::Datetime {
        // Python: `if self.env.context.get('tz') in all_timezones: tz = ZoneInfo(self.env.context['tz'])`
        if let Some(tz) = recs.env().context().get("tz").and_then(Value::as_str) {
            if odoo_tools::date_utils::all_timezones().iter().any(|name| name == tz) {
                todo!(
                    "TODO(port): models.py:1354 the tz-aware branch needs ZoneInfo and timezone-aware datetimes, which the port's Value model does not carry"
                );
            }
        }
    }

    // Python: `existing = sorted(group_value for group in groups if (group_value := group[0]))
    //     or [None]`
    let mut existing: Vec<DateOrDatetime> = Vec::new();
    for group in &groups {
        let value = group
            .idx(0)
            .ok_or_else(|| OdooError::internal("IndexError: tuple index out of range"))?;
        if value.is_truthy() {
            existing.push(value_to_oodt(value)?);
        }
    }
    existing.sort();
    // The kind of the existing group values decides the kind of the filled ones
    // (a datetime groupby is filled with midnight datetimes, a date groupby
    // with dates).
    let value_kind = existing.first().copied();
    let existing = if existing.is_empty() { None } else { Some(existing) };

    // Python: the bounds, from the parameters or from the existing groups
    let mut fill_from_oodt: Option<DateOrDatetime> = None;
    if let Some(from) = fill_from.filter(|value| !value.is_empty()) {
        // Python: `fill_from = Date.to_date(fill_from)` then
        // `date_utils.start_of(fill_from, granularity) - datetime.timedelta(days=days_offset)`
        let date = date_to_date(from)?;
        let start = date_utils::start_of(date, &granularity)?;
        let start = start - chrono::Duration::days(days_offset);
        fill_from_oodt = Some(promote_kind(DateOrDatetime::Date(start), value_kind));
    } else if let Some(first) = existing.as_ref().and_then(|existing| existing.first().copied()) {
        fill_from_oodt = Some(first);
    }
    let mut fill_to_oodt: Option<DateOrDatetime> = None;
    if let Some(to) = fill_to.filter(|value| !value.is_empty()) {
        let date = date_to_date(to)?;
        let start = date_utils::start_of(date, &granularity)?;
        let start = start - chrono::Duration::days(days_offset);
        fill_to_oodt = Some(promote_kind(DateOrDatetime::Date(start), value_kind));
    } else if let Some(last) = existing.as_ref().and_then(|existing| existing.last().copied()) {
        fill_to_oodt = Some(last);
    }

    // Python: `if not fill_to and fill_from: fill_to = fill_from`
    //         `elif not fill_from and fill_to: fill_from = fill_to`
    if fill_to_oodt.is_none() {
        fill_to_oodt = fill_from_oodt;
    } else if fill_from_oodt.is_none() {
        fill_from_oodt = fill_to_oodt;
    }
    let (Some(fill_from), Some(fill_to)) = (fill_from_oodt, fill_to_oodt) else {
        // Python: `if not fill_from and not fill_to: return groups`
        return Ok(groups);
    };

    // Python: `interval = READ_GROUP_TIME_GRANULARITY[granularity]`
    let interval = odoo_orm::utils::READ_GROUP_TIME_GRANULARITY
        .get(granularity.as_str())
        .ok_or_else(|| OdooError::internal(format!("KeyError: {granularity:?}")))?
        .clone();
    let mut fill_to = fill_to;
    if min_groups > 0 {
        // Python: `fill_to = max(fill_to, fill_from + (min_groups - 1) * interval)`
        let shifted = add_oodt(fill_from, &(&interval * (min_groups - 1)))?;
        if shifted > fill_to {
            fill_to = shifted;
        }
    }
    if fill_from > fill_to {
        return Ok(groups);
    }
    // Python: `empty_item = tuple(self._read_group_empty_value(spec) for spec in groupby[1:] + aggregates)`
    let mut empty_item: Vec<Value> = Vec::new();
    for spec in groupby.iter().skip(1).chain(aggregates.iter()) {
        empty_item.push(recs._read_group_empty_value(spec).await?);
    }
    // Python: `required_dates = list(date_utils.date_range(fill_from, fill_to, interval))`
    let required_dates = date_utils::date_range(fill_from, fill_to, interval)?;

    // Python: `if existing[0] is None: existing = list(required_dates)`
    //         `else: existing = sorted(set().union(existing, required_dates))`
    let all_existing = match existing {
        None => required_dates.clone(),
        Some(mut values) => {
            values.extend(required_dates);
            values.sort();
            values.dedup();
            values
        }
    };

    // Python: `groups_mapped = defaultdict(list)`
    //         `for group in groups: groups_mapped[group[0]].append(group)`
    let mut groups_mapped = Object::new();
    let mut falsy_groups: Vec<Value> = Vec::new();
    for group in groups {
        let key_value = group
            .idx(0)
            .cloned()
            .ok_or_else(|| OdooError::internal("IndexError: tuple index out of range"))?;
        // Python: the `False` key of `groups_mapped` (Python: `False == 0`)
        if key_value.py_eq(&Value::Bool(false)) || key_value.py_eq(&Value::Int(0)) {
            falsy_groups.push(group);
        } else {
            let key = id_key(&key_value);
            let entry = groups_mapped.entry(key).or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(rows) = entry {
                rows.push(group);
            }
        }
    }

    let mut result: Vec<Value> = Vec::new();
    for dt in all_existing {
        // Python: `if dt in groups_mapped: result.extend(groups_mapped[dt])`
        match groups_mapped.get(&id_key(&oodt_to_value(dt))).and_then(Value::as_array) {
            Some(rows) => result.extend(rows.iter().cloned()),
            None => {
                // Python: `result.append((dt, *empty_item))`
                let mut row = vec![oodt_to_value(dt)];
                row.extend(empty_item.iter().cloned());
                result.push(Value::Tuple(row));
            }
        }
    }
    // Python: `if False in groups_mapped: result.extend(groups_mapped[False])`
    result.extend(falsy_groups);
    Ok(result)
}

/// `groups` in the value shape of `_read_group` rows (tuples), dispatched
/// through the registered method.
#[allow(clippy::too_many_arguments)]
async fn web_read_group_fill_temporal_dispatch(
    recs: &Records,
    groups: Vec<Value>,
    groupby: &[String],
    aggregates: &[String],
    fill_from: Option<&str>,
    fill_to: Option<&str>,
    min_groups: i64,
) -> OdooResult<Vec<Value>> {
    let mut kwargs = Object::new();
    if let Some(fill_from) = fill_from {
        kwargs.insert("fill_from".to_string(), Value::from(fill_from));
    }
    if let Some(fill_to) = fill_to {
        kwargs.insert("fill_to".to_string(), Value::from(fill_to));
    }
    if min_groups > 0 {
        kwargs.insert("min_groups".to_string(), Value::Int(min_groups));
    }
    let args = vec![
        Value::from_vec(groups),
        Value::from_vec(groupby.iter().map(|g| Value::from(g.as_str())).collect::<Vec<_>>()),
        Value::from_vec(aggregates.iter().map(|a| Value::from(a.as_str())).collect::<Vec<_>>()),
    ];
    let ret = recs.call("_web_read_group_fill_temporal", &args, &kwargs).await?;
    let Ret::Value(value) = ret else {
        return Err(OdooError::internal("_web_read_group_fill_temporal() did not return a value"));
    };
    value
        .as_array()
        .cloned()
        .ok_or_else(|| OdooError::internal("_web_read_group_fill_temporal() did not return a list"))
}

odoo_orm::method! {
    /// `_web_read_group_fill_temporal(groups, groupby, aggregates,
    /// fill_from=False, fill_to=False, min_groups=False)` (models.py:1253):
    /// helper method for filling date/datetime 'holes' in a result for the
    /// first groupby.
    pub async fn _web_read_group_fill_temporal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let groups: Vec<Value> = p.get("groups", Vec::new())?;
        let groupby: Vec<String> = p.get("groupby", Vec::new())?;
        let aggregates: Vec<String> = p.get("aggregates", Vec::new())?;
        let fill_from: Option<String> = p.opt("fill_from")?;
        let fill_to: Option<String> = p.opt("fill_to")?;
        let min_groups: Option<i64> = p.opt("min_groups")?;
        p.done()?;
        let result = web_read_group_fill_temporal_impl(
            recs,
            groups,
            &groupby,
            &aggregates,
            fill_from.as_deref(),
            fill_to.as_deref(),
            min_groups.unwrap_or_default(),
        )
        .await?;
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

/// The `fill_temporal` context entry as the kwargs of
/// `_web_read_group_fill_temporal` (Python: `**fill_temporal`).
fn fill_temporal_kwargs(value: Option<&Value>) -> OdooResult<(Option<String>, Option<String>, i64)> {
    let Some(Value::Object(dict)) = value else {
        // Python: `if not isinstance(fill_temporal, dict): fill_temporal = {}`
        return Ok((None, None, 0));
    };
    for key in dict.keys() {
        if !matches!(key.as_str(), "fill_from" | "fill_to" | "min_groups") {
            // Python: an unknown key of `**fill_temporal` is a TypeError
            return Err(OdooError::internal(format!(
                "got an unexpected keyword argument '{key}'"
            )));
        }
    }
    // Python: `Date.to_date(value)` accepts a date/datetime object as well as
    // a string; the port formats the value objects in the server format.
    let as_date_string = |key: &str| -> OdooResult<Option<String>> {
        match dict.get(key) {
            Some(Value::Date(date)) => Ok(Some(date.format("%Y-%m-%d").to_string())),
            Some(Value::Datetime(dt)) => Ok(Some(dt.format("%Y-%m-%d %H:%M:%S").to_string())),
            Some(value) if value.is_truthy() => Ok(Some(
                value
                    .as_str()
                    .map(str::to_string)
                    .ok_or_else(|| OdooError::internal(format!("{key} must be a date or a string")))?,
            )),
            _ => Ok(None),
        }
    };
    let min_groups = match dict.get("min_groups") {
        Some(value) if value.is_truthy() => value
            .to_i64()
            .ok_or_else(|| OdooError::internal("min_groups must be an int"))?,
        _ => 0,
    };
    Ok((as_date_string("fill_from")?, as_date_string("fill_to")?, min_groups))
}

/// A group value of `fill_temporal` as a date or datetime.
fn value_to_oodt(value: &Value) -> OdooResult<DateOrDatetime> {
    match value {
        Value::Date(date) => Ok(DateOrDatetime::Date(*date)),
        Value::Datetime(dt) => Ok(DateOrDatetime::Datetime(*dt)),
        other => Err(OdooError::internal(format!(
            "a fill_temporal group value must be a date or a datetime, got {}",
            other.py_repr()
        ))),
    }
}

fn oodt_to_value(value: DateOrDatetime) -> Value {
    match value {
        DateOrDatetime::Date(date) => Value::Date(date),
        DateOrDatetime::Datetime(dt) => Value::Datetime(dt),
    }
}

/// A bound computed from a string is a date; when the groups carry datetimes,
/// the bound is promoted to midnight (Python compares dates and datetimes
/// through the date superclass; the port keeps one value kind per groupby).
fn promote_kind(value: DateOrDatetime, kind: Option<DateOrDatetime>) -> DateOrDatetime {
    match (value, kind) {
        (DateOrDatetime::Date(date), Some(DateOrDatetime::Datetime(_))) => DateOrDatetime::Datetime(
            date.and_hms_opt(0, 0, 0).expect("midnight is a valid time"),
        ),
        (value, _) => value,
    }
}

/// `fill_from + (min_groups - 1) * interval`.
fn add_oodt(value: DateOrDatetime, delta: &RelativeDelta) -> OdooResult<DateOrDatetime> {
    match value {
        DateOrDatetime::Date(date) => Ok(DateOrDatetime::Date(date_utils::add(date, delta.clone())?)),
        DateOrDatetime::Datetime(dt) => Ok(DateOrDatetime::Datetime(date_utils::add(dt, delta.clone())?)),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use chrono::Datelike;

    use odoo_orm::addon::ModelDef;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::{FieldDef, SelectionSpec};
    use odoo_orm::method::Method;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    use super::*;

    /// Set the field up on its model, like the registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// A registry with a `test.model` carrying this unit's methods and the
    /// fields the grouped-read tests need.
    fn fixture() -> (Environment, Arc<ModelClass>) {
        let mut registry = Registry::init("web_base_1_group_test", Vec::new());
        let mut class = ModelClass::new("test.model", ModelMeta::new("test.model"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), defined("test.model", FieldDef::char("name")));
        class.fields.insert(
            "amount".into(),
            defined("test.model", FieldDef::float("amount").aggregator("sum")),
        );
        class.fields.insert(
            "state".into(),
            defined(
                "test.model",
                FieldDef::selection(
                    "state",
                    SelectionSpec::Static(vec![("draft".to_string(), "Draft".to_string())]),
                ),
            ),
        );
        class.fields.insert("date".into(), defined("test.model", FieldDef::date("date")));
        let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in super::super::Base.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("test.model", Arc::new(class.clone()));
        (Environment::detached(Arc::new(registry)), Arc::new(class))
    }

    fn recs() -> Records {
        let (env, class) = fixture();
        Records::new(env, class, ())
    }

    /// A month group row: `(date, count)`.
    fn month_row(year: i32, month: u32, count: i64) -> Value {
        let date = chrono::NaiveDate::from_ymd_opt(year, month, 1).expect("valid date");
        Value::Tuple(vec![Value::Date(date), Value::Int(count)])
    }

    /// The groupby value of every row of a `fill_temporal` result.
    fn group_values(rows: &[Value]) -> Vec<Value> {
        rows.iter().filter_map(|row| row.idx(0).cloned()).collect()
    }

    /// `web_read_group`'s order parsing (models.py:714-726).
    #[test]
    fn test_parse_web_read_group_order() {
        // a plain order with its direction normalized
        let dict_order = parse_web_read_group_order(Some("name asc")).unwrap();
        assert_eq!(dict_order.get("name").and_then(Value::as_str), Some("ASC"));
        // several terms, mixed directions
        let dict_order = parse_web_read_group_order(Some("amount desc, id")).unwrap();
        assert_eq!(dict_order.len(), 2);
        assert_eq!(dict_order.get("amount").and_then(Value::as_str), Some("DESC"));
        assert_eq!(dict_order.get("id").and_then(Value::as_str), Some("ASC"));
        // the default direction is ASC
        let dict_order = parse_web_read_group_order(Some("name")).unwrap();
        assert_eq!(dict_order.get("name").and_then(Value::as_str), Some("ASC"));
        // the NULLS placement is upper-cased and kept with the direction
        let dict_order = parse_web_read_group_order(Some("name desc nulls last")).unwrap();
        assert_eq!(dict_order.get("name").and_then(Value::as_str), Some("DESC NULLS LAST"));
        // a property is kept in the key (models.py:720-722)
        let dict_order = parse_web_read_group_order(Some("partner_id.code asc")).unwrap();
        assert_eq!(dict_order.get("partner_id.code").and_then(Value::as_str), Some("ASC"));
        // no order at all
        assert!(parse_web_read_group_order(None).unwrap().is_empty());
        // an invalid term raises (Python: ValueError)
        let err = parse_web_read_group_order(Some("name two words")).unwrap_err();
        assert!(err.to_string().contains("Invalid order"), "{err}");
        assert!(err.to_string().contains("'name two words'"), "{err}");
    }

    /// `_get_read_group_order` (models.py:840-865).
    #[tokio::test]
    async fn test_get_read_group_order() {
        let recs = recs();

        // no dict order: the groupby itself
        let order = get_read_group_order(&recs, &Object::new(), &["state".to_string()], &["__count".to_string()])
            .await
            .unwrap();
        assert_eq!(order, "state");

        // an order on the groupby term moves it first, with its direction
        let dict_order = vals! {"state": "DESC"};
        let order = get_read_group_order(&recs, &dict_order, &["state".to_string()], &["__count".to_string()])
            .await
            .unwrap();
        assert_eq!(order, "state DESC");

        // an order on an aggregate field uses the aggregate spec
        let dict_order = vals! {"amount": "ASC"};
        let order = get_read_group_order(
            &recs,
            &dict_order,
            &["state".to_string()],
            &["amount:sum".to_string(), "__count".to_string()],
        )
        .await
        .unwrap();
        assert_eq!(order, "amount:sum ASC, state");

        // without an aggregate spec, the field's default aggregator is used
        let order = get_read_group_order(
            &recs,
            &dict_order,
            &["state".to_string()],
            &["__count".to_string()],
        )
        .await
        .unwrap();
        assert_eq!(order, "amount:sum ASC, state");

        // an order on __count
        let dict_order = vals! {"__count": "DESC"};
        let order = get_read_group_order(&recs, &dict_order, &["state".to_string()], &[])
            .await
            .unwrap();
        assert_eq!(order, "__count DESC, state");

        // a groupby with a granularity matches its field prefix
        let dict_order = vals! {"date": "ASC"};
        let order = get_read_group_order(&recs, &dict_order, &["date:month".to_string()], &["__count".to_string()])
            .await
            .unwrap();
        assert_eq!(order, "date:month ASC");

        // an ordered field that is nowhere: only the remaining groupby
        let dict_order = vals! {"nope": "ASC"};
        let order = get_read_group_order(&recs, &dict_order, &["state".to_string()], &["__count".to_string()])
            .await
            .unwrap();
        assert_eq!(order, "state");
    }

    /// `web_read_group` validations (models.py:697-699, 717-719): at least one
    /// groupby, a valid order string.
    #[tokio::test]
    async fn test_web_read_group_validations() {
        let recs = recs();

        // an empty groupby
        let err = recs
            .call("web_read_group", &[v!([]), v!([])], &Object::new())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Need at least one item to groupby"), "{err}");

        // an invalid order string
        let err = recs
            .call(
                "web_read_group",
                &[v!([]), v!(["name"]), v!([]), Value::Null, v!(0), v!("name two words")],
                &Object::new(),
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Invalid order"), "{err}");
    }

    /// `_web_read_group_fill_temporal` (models.py:1253): the docstring example
    /// — data for June, September and December, filled up to December.
    #[tokio::test]
    async fn test_fill_temporal_fills_the_missing_months() {
        let recs = recs();
        let groups = vec![month_row(2024, 6, 3), month_row(2024, 9, 1), month_row(2024, 12, 5)];
        let ret = recs
            .call(
                "_web_read_group_fill_temporal",
                &[Value::from_vec(groups), v!(["date:month"]), v!(["__count"])],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(Value::Array(rows)) = ret else { panic!("expected a list") };
        assert_eq!(rows.len(), 7, "June to December, every month");
        let dates: Vec<(i32, u32)> = group_values(&rows)
            .into_iter()
            .map(|value| {
                let date = value.as_date().expect("a date");
                (date.year(), date.month())
            })
            .collect();
        assert_eq!(
            dates,
            vec![(2024, 6), (2024, 7), (2024, 8), (2024, 9), (2024, 10), (2024, 11), (2024, 12)]
        );
        // the filled groups carry the empty aggregate value of __count (0)
        let counts: Vec<i64> = rows
            .iter()
            .map(|row| row.idx(1).and_then(Value::as_i64).expect("a count"))
            .collect();
        assert_eq!(counts, vec![3, 0, 0, 1, 0, 0, 5]);
    }

    /// `_web_read_group_fill_temporal` with explicit bounds (models.py:1283-
    /// 1307): the filling only occurs between `fill_from` and `fill_to`, the
    /// groups outside the bounds are kept.
    #[tokio::test]
    async fn test_fill_temporal_with_bounds() {
        let recs = recs();
        let groups = vec![month_row(2024, 6, 3), month_row(2024, 9, 1), month_row(2024, 12, 5)];
        let ret = recs
            .call(
                "_web_read_group_fill_temporal",
                &[Value::from_vec(groups), v!(["date:month"]), v!(["__count"])],
                &vals! {"fill_from": "2024-08-01", "fill_to": "2024-10-01"},
            )
            .await
            .unwrap();
        let Ret::Value(Value::Array(rows)) = ret else { panic!("expected a list") };
        // June and December are kept, August-October are filled in between
        let dates: Vec<(i32, u32)> = group_values(&rows)
            .into_iter()
            .map(|value| {
                let date = value.as_date().expect("a date");
                (date.year(), date.month())
            })
            .collect();
        assert_eq!(dates, vec![(2024, 6), (2024, 8), (2024, 9), (2024, 10), (2024, 12)]);
    }

    /// `_web_read_group_fill_temporal` passes non-temporal groupbys through,
    /// and appends the falsy groups at the end (models.py:1408-1409).
    #[tokio::test]
    async fn test_fill_temporal_passthrough_and_falsy_groups() {
        let recs = recs();

        // a char groupby: the groups are returned as they are
        let groups = vec![Value::Tuple(vec![v!("draft"), Value::Int(2)])];
        let ret = recs
            .call(
                "_web_read_group_fill_temporal",
                &[Value::from_vec(groups.clone()), v!(["state"]), v!(["__count"])],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(Value::Array(rows)) = ret else { panic!("expected a list") };
        assert_eq!(rows, groups);

        // a falsy group value goes last
        let groups = vec![
            Value::Tuple(vec![Value::Bool(false), Value::Int(9)]),
            month_row(2024, 6, 3),
            month_row(2024, 7, 1),
        ];
        let ret = recs
            .call(
                "_web_read_group_fill_temporal",
                &[Value::from_vec(groups), v!(["date:month"]), v!(["__count"])],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(Value::Array(rows)) = ret else { panic!("expected a list") };
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], month_row(2024, 6, 3));
        assert_eq!(rows[1], month_row(2024, 7, 1));
        assert_eq!(rows[2], Value::Tuple(vec![Value::Bool(false), Value::Int(9)]));
    }

    /// `min_groups` extends the filling (models.py:1309-1323).
    #[tokio::test]
    async fn test_fill_temporal_min_groups() {
        let recs = recs();
        let groups = vec![month_row(2024, 9, 1)];
        let ret = recs
            .call(
                "_web_read_group_fill_temporal",
                &[Value::from_vec(groups), v!(["date:month"]), v!(["__count"])],
                &vals! {"min_groups": 3},
            )
            .await
            .unwrap();
        let Ret::Value(Value::Array(rows)) = ret else { panic!("expected a list") };
        let dates: Vec<(i32, u32)> = group_values(&rows)
            .into_iter()
            .map(|value| {
                let date = value.as_date().expect("a date");
                (date.year(), date.month())
            })
            .collect();
        assert_eq!(dates, vec![(2024, 9), (2024, 10), (2024, 11)]);
    }

    /// `_add_groupby_values` (models.py:815): without a specification (or with
    /// one disjoint from the groupby) the groups are untouched.
    #[tokio::test]
    async fn test_add_groupby_values_disjoint() {
        let recs = recs();
        let groups = vec![Value::Object(vals! {"state": v!(["draft", "Draft"]), "__count": 2})];

        // no specification
        let ret = recs
            .call(
                "_add_groupby_values",
                &[Value::Null, v!(["state"]), Value::from_vec(groups.clone())],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(Value::Array(result)) = ret else { panic!("expected a list") };
        assert_eq!(result, groups);

        // a specification for another groupby
        let ret = recs
            .call(
                "_add_groupby_values",
                &[v!({"name": {}}), v!(["state"]), Value::from_vec(groups.clone())],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(Value::Array(result)) = ret else { panic!("expected a list") };
        assert_eq!(result, groups);
    }

    /// `_web_read_group_field_expand` (models.py:1199): the gating conditions.
    /// No field of the fixture carries a `group_expand`, so the registered form
    /// answers null whenever the gating passes (the expandable fields are
    /// covered by [`test_web_read_group_expand`]).
    #[tokio::test]
    async fn test_web_read_group_field_expand_gating() {
        let recs = recs();
        let expand_recs = recs.with_context(vals! {"read_group_expand": true});

        // single groupby without a dot: the gating passes, but `state` has no
        // group_expand
        let ret = expand_recs
            .call("_web_read_group_field_expand", &[v!(["state"])], &Object::new())
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert!(value.is_null(), "{value}");

        // several groupbys: not expandable
        let ret = expand_recs
            .call("_web_read_group_field_expand", &[v!(["state", "name"])], &Object::new())
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert!(value.is_null());

        // a dotted groupby: not expandable
        let ret = expand_recs
            .call("_web_read_group_field_expand", &[v!(["partner_id.name"])], &Object::new())
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert!(value.is_null());

        // without the context key: not expandable
        let ret = recs
            .call("_web_read_group_field_expand", &[v!(["state"])], &Object::new())
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert!(value.is_null());

        // an unknown field is an error (Python: KeyError)
        let err = expand_recs
            .call("_web_read_group_field_expand", &[v!(["nope"])], &Object::new())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("nope"), "{err}");
    }

    odoo_orm::method! {
        /// `_expand_stages(groups, domain)`: the `group_expand` method of
        /// `stage_id` — the ids of all the stages, the found ones appended.
        async fn expand_stages(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let found = Vec::<Value>::from_value(&args[0])?;
            let mut all = vec![v!(3), v!(1), v!(2)];
            for id in found {
                if !all.contains(&id) {
                    all.push(id);
                }
            }
            Ok(Ret::Value(Value::from_vec(all)))
        }
    }

    /// `test.model` with a group-expandable selection `state` (`group_expand
    /// = True`), a group-expandable many2one `stage_id` (the method form) and
    /// an `amount` to aggregate.
    fn expand_fixture() -> Records {
        let mut registry = Registry::init("web_base_1_expand_test", Vec::new());
        let mut stage = ModelClass::new("test.stage", ModelMeta::new("test.stage"));
        stage.fields.insert("id".into(), FieldDef::id());
        registry.set_model("test.stage", Arc::new(stage));

        let mut class = ModelClass::new("test.model", ModelMeta::new("test.model"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert(
            "amount".into(),
            defined("test.model", FieldDef::float("amount").aggregator("sum")),
        );
        class.fields.insert(
            "state".into(),
            defined(
                "test.model",
                FieldDef::selection(
                    "state",
                    SelectionSpec::Static(vec![("draft".to_string(), "Draft".to_string()), ("posted".to_string(), "Posted".to_string())]),
                )
                .group_expand(true),
            ),
        );
        class.fields.insert(
            "stage_id".into(),
            defined("test.model", FieldDef::many2one("stage_id", "test.stage").group_expand("_expand_stages")),
        );
        class.methods.insert(
            "_expand_stages".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_expand_stages", expand_stages)])),
        );
        registry.set_model("test.model", Arc::new(class));
        let registry = Arc::new(registry);
        let env = Environment::detached(registry.clone());
        let class = env.registry().get_model("test.model").expect("model registered");
        Records::new(env, class, ())
    }

    /// `_web_read_group_field_expand` answers the expandable fields, and
    /// `_web_read_group_expand` adds the empty groups (models.py:1199, 1211).
    #[tokio::test]
    async fn test_web_read_group_expand() {
        let recs = expand_fixture();
        let expand_recs = recs.with_context(vals! {"read_group_expand": true});

        // the gating answers the expandable field, None for the others
        let field = web_read_group_field_expand(&expand_recs, &["state".to_string()]).await.unwrap();
        assert_eq!(field.map(|field| field.name), Some("state".to_string()));
        assert!(web_read_group_field_expand(&expand_recs, &["amount".to_string()]).await.unwrap().is_none());
        assert!(web_read_group_field_expand(&recs, &["state".to_string()]).await.unwrap().is_none());

        let domain = Domain::new(&v!([])).unwrap();

        // selection: a group per option; the found group keeps its aggregates
        let groups = vec![Value::Tuple(vec![v!("posted"), v!(2), v!(5)])];
        let expanded =
            web_read_group_expand(&recs, &domain, &groups, "state", &["__count".to_string(), "amount:sum".to_string()], "state")
                .await
                .unwrap();
        assert_eq!(
            expanded,
            vec![
                Value::Tuple(vec![v!("draft"), v!(0), v!(false)]),
                Value::Tuple(vec![v!("posted"), v!(2), v!(5)]),
            ]
        );

        // '<spec> desc' in the order reverses the expanded groups
        let expanded =
            web_read_group_expand(&recs, &domain, &groups, "state", &["__count".to_string(), "amount:sum".to_string()], "state DESC, id")
                .await
                .unwrap();
        assert_eq!(
            expanded,
            vec![
                Value::Tuple(vec![v!("posted"), v!(2), v!(5)]),
                Value::Tuple(vec![v!("draft"), v!(0), v!(false)]),
            ]
        );

        // many2one: the ids found travel to `_expand_stages`, an unlisted one
        // is appended with its aggregates
        let groups = vec![Value::Tuple(vec![v!(7), v!(1)]), Value::Tuple(vec![v!(1), v!(4)])];
        let expanded = web_read_group_expand(&recs, &domain, &groups, "stage_id", &["__count".to_string()], "stage_id")
            .await
            .unwrap();
        assert_eq!(
            expanded,
            vec![
                Value::Tuple(vec![v!(3), v!(0)]),
                Value::Tuple(vec![v!(1), v!(4)]),
                Value::Tuple(vec![v!(2), v!(0)]),
                Value::Tuple(vec![v!(7), v!(1)]),
            ]
        );
    }
}
