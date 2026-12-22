//! Port of the read-group formatting part of `odoo/addons/web/models/models.py`
//! (unit web-base-2): `_web_read_group_format`,
//! `_web_read_group_groupby_formatter`,
//! `_web_read_group_groupby_properties_formatter` and `read_progress_bar`
//! (Python lines 1413-1684).
//!
//! Python's groupby formatters return *closures*; a closure cannot travel
//! through a dynamic `call` (docs/ORM_DESIGN.md §13), so the two formatter
//! methods are ported as free functions ([`groupby_formatter`] and
//! [`groupby_properties_formatter`]) used by the internal callers, and their
//! registered `method!` wrappers are `todo!`s. The same holds for
//! `formatted_read_group` (unit web-base-1), which `read_progress_bar`
//! calls: the call site is a `todo!` until that unit lands.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::fields::FieldType;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;
use odoo_orm::utils::{READ_GROUP_NUMBER_GRANULARITY, READ_GROUP_TIME_GRANULARITY};

use super::shared;

/// The formatter of one groupby spec (Python: the closure returned by
/// `_web_read_group_groupby_formatter`): maps a raw groupby value to its
/// formatted value and to the domain that the group value represents.
pub(crate) type FormatterOutput = OdooResult<(Value, Domain)>;
pub(crate) type FormatterFuture = Pin<Box<dyn Future<Output = FormatterOutput> + Send>>;
pub(crate) type GroupbyFormatter = Box<dyn Fn(&Value) -> FormatterFuture + Send + Sync>;

// ---------------------------------------------------------------------------
// _web_read_group_format (models.py:1413).
// ---------------------------------------------------------------------------

method! {
    /// `_web_read_group_format(groupby, aggregates, groups)` (models.py:1413):
    /// format the raw values of `_read_group` for the webclient (the
    /// registered method).
    pub(crate) async fn web_read_group_format(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let groupby: Vec<String> = p.get("groupby", Vec::new())?;
        let aggregates: Vec<String> = p.get("aggregates", Vec::new())?;
        let groups: Vec<Value> = p.get("groups", Vec::new())?;
        p.done()?;
        let result = web_read_group_format_impl(recs, &groupby, &aggregates, &groups).await?;
        Ok(Ret::Value(Value::from_vec(result.into_iter().map(Value::Object))))
    }
}

/// The body of `_web_read_group_format`.
pub(crate) async fn web_read_group_format_impl(
    recs: &Records,
    groupby: &[String],
    aggregates: &[String],
    groups: &[Value],
) -> OdooResult<Vec<Object>> {
    let mut result: Vec<Object> = groups
        .iter()
        .map(|_| {
            let mut dict_group = Object::new();
            dict_group.insert("__extra_domains".to_string(), v!([]));
            dict_group
        })
        .collect();
    if groups.is_empty() {
        return Ok(result);
    }
    // column_iterator = zip(*groups), materialized (consumed twice below)
    let width = groups.iter().map(|group| group.as_slice().map(<[Value]>::len).unwrap_or(0)).max().unwrap_or(0);
    let columns: Vec<Vec<Value>> = (0..width)
        .map(|index| {
            groups
                .iter()
                .map(|group| group.idx(index).cloned().unwrap_or(Value::Null))
                .collect()
        })
        .collect();
    // the extra domains of each group, kept out of the dicts until they are
    // combined (Python keeps them under '__extra_domains' and pops them)
    let mut extra_domains: Vec<Vec<Domain>> = vec![Vec::new(); groups.len()];

    for (spec_index, groupby_spec) in groupby.iter().enumerate() {
        let values = &columns[spec_index];
        let formatter = groupby_formatter(recs, groupby_spec, values).await?;
        for (group_index, value) in values.iter().enumerate() {
            let (formatted, additional_domain) = formatter(value).await?;
            result[group_index].insert(groupby_spec.clone(), formatted);
            extra_domains[group_index].push(additional_domain);
        }

        // Add fold information only if read_group_expand is activated (for
        // kanban/list)
        add_fold_information(recs, groupby, values, &mut result).await?;
    }

    // Reconstruct groups domain part
    for (group_index, dict_group) in result.iter_mut().enumerate() {
        let combined = Domain::and_all(extra_domains[group_index].drain(..));
        // Python: `dict_group.pop('__extra_domains')`
        dict_group.shift_remove("__extra_domains");
        dict_group.insert("__extra_domain".to_string(), Value::from_vec(combined.iter_legacy()));
    }

    for (aggregate_index, aggregate_spec) in aggregates.iter().enumerate() {
        let values = &columns[groupby.len() + aggregate_index];
        for (group_index, value) in values.iter().enumerate() {
            result[group_index].insert(aggregate_spec.clone(), value.clone());
        }
    }

    Ok(result)
}

/// The `__fold` information block of `_web_read_group_format` (Python: the
/// `field := self._web_read_group_field_expand(groupby)` branch).
///
/// `_web_read_group_field_expand` belongs to unit web-base-1 and returns a
/// `Field`, which cannot travel through a dynamic `call` (contract §13), so
/// its representable conditions are re-evaluated here
/// ([`expand_conditions`]).
async fn add_fold_information(
    recs: &Records,
    groupby: &[String],
    values: &[Value],
    result: &mut [Object],
) -> OdooResult<()> {
    let Some(_field) = expand_conditions(recs, groupby)? else {
        return Ok(());
    };
    let _ = (values.len(), result.len());
    // Python: `and field.group_expand` — the port's `FieldDef` carries no
    // `group_expand` attribute yet, so the expandable-field check cannot be
    // evaluated; the ported fold logic below is unreachable until it exists.
    todo!(
        "TODO(port): models.py:1206/1433 `field.group_expand` is not represented on FieldDef \
         (unit orm-fields); the fold logic below is the port of the branch"
    );
    #[allow(unreachable_code)]
    {
        let field = _field;
        if !field.ty.is_relational() {
            return Ok(());
        }
        let model = recs.model(field.comodel().unwrap_or_default());
        // Python: `fold_name = model._fold_name` — the class attribute
        // defaults to 'active' and the port's ModelMeta carries no
        // `_fold_name` yet.
        let fold_name = "active";
        if model.class().field(fold_name).is_none() {
            return Ok(()); // Python `continue`
        }
        for (group_index, value) in values.iter().enumerate() {
            if !value.is_truthy() {
                // Python `value.sudo()[fold_name]` would crash on `False`;
                // after an expansion every group value is a record.
                continue;
            }
            let id = Id::from_value(value)?;
            let fold = model.browse(vec![id]).sudo(true).get(fold_name).await?;
            result[group_index].insert("__fold".to_string(), fold);
        }
    }
    Ok(())
}

/// The representable conditions of `_web_read_group_field_expand`
/// (models.py:1199): a single groupby spec, the `read_group_expand` context
/// flag, no dotted path, and an existing field. The final
/// `field.group_expand` check is a `todo!` (not represented on `FieldDef`).
fn expand_conditions(recs: &Records, groupby: &[String]) -> OdooResult<Option<FieldDef>> {
    if groupby.len() != 1 {
        return Ok(None);
    }
    let expand_flag = recs.env().context().get("read_group_expand").map(Value::is_truthy).unwrap_or(false);
    if !expand_flag {
        return Ok(None);
    }
    if groupby[0].contains('.') {
        return Ok(None);
    }
    let field_name = groupby[0].split(':').next().unwrap_or_default();
    match recs.class().field(field_name) {
        Some(_) => todo!(
            "TODO(port): models.py:1206 `field.group_expand` is not represented on FieldDef \
             (unit orm-fields)"
        ),
        None => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// _web_read_group_groupby_formatter (models.py:1451).
// ---------------------------------------------------------------------------

method! {
    /// `_web_read_group_groupby_formatter(groupby_spec, values)`
    /// (models.py:1451): the registered method. Python returns a formatter
    /// *closure*, which cannot travel through a dynamic `call` (contract
    /// §13); the implementation lives in [`groupby_formatter`].
    pub(crate) async fn web_read_group_groupby_formatter(
        _recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        todo!(
            "TODO(port): models.py:1451 returns a formatter closure which cannot travel through \
             call (contract §13); internal callers use read_group::groupby_formatter"
        )
    }
}

/// The body of `_web_read_group_groupby_formatter`: return a formatter that
/// maps a raw groupby value to its value/label and to the domain that the
/// group value represents.
pub(crate) async fn groupby_formatter(
    recs: &Records,
    groupby_spec: &str,
    values: &[Value],
) -> OdooResult<GroupbyFormatter> {
    let field_path = groupby_spec.split(':').next().unwrap_or_default();
    let (field_name, has_remaining_path) = match field_path.split_once('.') {
        Some((field_name, _remaining_path)) => (field_name.to_string(), true),
        None => (field_path.to_string(), false),
    };
    let field = recs.class().get_field(&field_name)?.clone();
    let env = recs.env().clone();

    if has_remaining_path && field.ty == FieldType::Many2one {
        let comodel_name = field.comodel().unwrap_or_default().to_string();
        let model = recs.model(&comodel_name);
        let sub_spec = groupby_spec.split_once('.').map(|(_, rest)| rest).unwrap_or_default();
        // the recursion needs boxing (an async fn cannot recurse); the
        // formatter is shared through an Arc (a `Box<dyn Fn>` is not Clone)
        let sub_formatter = Arc::new(
            Box::pin(groupby_formatter(&model, sub_spec, values)).await? as GroupbyFormatter
        );
        let sub_field_name = field_name.clone();

        return Ok(Box::new(move |value: &Value| {
            let sub_formatter = Arc::clone(&sub_formatter);
            let field_name = sub_field_name.clone();
            let value = value.clone();
            Box::pin(async move {
                let (value, domain) = (*sub_formatter)(&value).await?;
                if !value.is_truthy() {
                    return Ok((
                        value,
                        Domain::condition(field_name.as_str(), "not any", v!([]))
                            .or_(Domain::condition(field_name.as_str(), "any", domain)),
                    ));
                }
                Ok((value, Domain::condition(field_name.as_str(), "any", domain)))
            }) as FormatterFuture
        }));
    }

    if field.ty == FieldType::Many2many {
        // Special case for many2many because (<many2many>, '=', False) domain
        // bypasses ir.rule.
        let field_name = field_name.clone();
        let comodel = env.model(field.comodel().unwrap_or_default());
        return Ok(Box::new(move |value: &Value| {
            let field_name = field_name.clone();
            let comodel = comodel.clone();
            let value = value.clone();
            Box::pin(async move {
                if !value.is_truthy() {
                    return Ok((v!(false), Domain::condition(field_name.as_str(), "not any", v!([]))));
                }
                let id = Id::from_value(&value)?;
                let display_name = comodel.browse(vec![id.clone()]).sudo(true).get("display_name").await?;
                Ok((
                    Value::Tuple(vec![value.clone(), display_name]),
                    Domain::condition(field_name.as_str(), "=", id.to_value()),
                ))
            }) as FormatterFuture
        }));
    }

    if field.ty == FieldType::Many2one || field_name == "id" {
        let field_name = field_name.clone();
        // the comodel of `id` is the model itself
        let comodel = env.model(if field.ty == FieldType::Many2one {
            field.comodel().unwrap_or_default()
        } else {
            recs.model_name()
        });
        return Ok(Box::new(move |value: &Value| {
            let field_name = field_name.clone();
            let comodel = comodel.clone();
            let value = value.clone();
            Box::pin(async move {
                if !value.is_truthy() {
                    return Ok((v!(false), Domain::condition(field_name.as_str(), "=", v!(false))));
                }
                let id = Id::from_value(&value)?;
                let display_name = comodel.browse(vec![id.clone()]).sudo(true).get("display_name").await?;
                Ok((
                    Value::Tuple(vec![id.to_value(), display_name]),
                    Domain::condition(field_name.as_str(), "=", id.to_value()),
                ))
            }) as FormatterFuture
        }));
    }

    if field.ty == FieldType::Date || field.ty == FieldType::Datetime {
        if !groupby_spec.contains(':') {
            // Python: assert ':' in groupby_spec, "Granularity is missing"
            return Err(OdooError::internal("Granularity is missing"));
        }
        let granularity = groupby_spec.split(':').nth(1).unwrap_or_default().to_string();
        if READ_GROUP_TIME_GRANULARITY.contains_key(granularity.as_str()) {
            return time_granularity_formatter(recs, &field, &field_name, &granularity).await;
        }
        if let Some(part_name) = READ_GROUP_NUMBER_GRANULARITY.get(granularity.as_str()).copied() {
            let property_path = format!("{field_name}.{part_name}");
            let field_name = field_name.clone();
            return Ok(Box::new(move |value: &Value| {
                let property_path = property_path.clone();
                let field_name = field_name.clone();
                let value = value.clone();
                Box::pin(async move {
                    if value.is_null() {
                        // Python returns a one-element list here, which would
                        // crash the `a, b = formatter(value)` unpacking of
                        // `_web_read_group_format`; the port returns the pair
                        // the code obviously means.
                        return Ok((Value::Null, Domain::condition(field_name.as_str(), "=", Value::Null)));
                    }
                    Ok((value.clone(), Domain::condition(property_path.as_str(), "=", value.clone())))
                }) as FormatterFuture
            }));
        }
        return Err(OdooError::internal(format!(
            "{} isn't a valid granularity",
            Value::from(granularity.as_str()).py_repr()
        )));
    }

    if field.ty == FieldType::Properties {
        return groupby_properties_formatter(recs, groupby_spec, values).await;
    }

    // lambda value: (value, Domain(field_name, '=', value))
    let field_name = field_name.clone();
    Ok(Box::new(move |value: &Value| {
        let field_name = field_name.clone();
        let value = value.clone();
        Box::pin(async move {
            Ok((value.clone(), Domain::condition(field_name.as_str(), "=", value)))
        }) as FormatterFuture
    }))
}

/// The formatter of a time granularity (Python `formatter_time_granularity`,
/// models.py:1499).
async fn time_granularity_formatter(
    recs: &Records,
    field: &FieldDef,
    field_name: &str,
    granularity: &str,
) -> OdooResult<GroupbyFormatter> {
    let field_name = field_name.to_string();
    let granularity = granularity.to_string();
    let field_is_datetime = field.ty == FieldType::Datetime;
    let interval = READ_GROUP_TIME_GRANULARITY.get(granularity.as_str()).cloned().unwrap_or_default();
    let fmt = shared::server_format(field_is_datetime);
    let first_week_day = if granularity == "week" {
        // Python: week labels come from `date_utils.weeknumber`, driven by
        // the locale's first week day (the language `week_start` here).
        Some(shared::lang_week_start(recs).await?)
    } else {
        None
    };
    let tz = if field_is_datetime {
        shared::context_tz_name(recs).map(|_| recs.env().tz())
    } else {
        None
    };
    // Python reads `locale = get_lang(self.env).code` inside the factory for
    // the babel calls (the port renders English labels).

    Ok(Box::new(move |value: &Value| {
        let field_name = field_name.clone();
        let granularity = granularity.clone();
        let interval = interval.clone();
        let first_week_day = first_week_day;
        let tz = tz;
        let value = value.clone();
        Box::pin(async move {
            if !value.is_truthy() {
                return Ok((value.clone(), Domain::condition(field_name.as_str(), "=", value)));
            }
            let mut range_start = value.clone();
            let mut range_end = shared::value_add_interval(&value, &interval)?;
            // what the label is rendered from (Python: babel sees
            // `range_start` (UTC) with `tzinfo=tz`, i.e. the local time)
            let mut label_source = value.clone();
            if field_is_datetime {
                if let Some(tz) = &tz {
                    let start_utc = shared::local_to_utc(shared::value_as_datetime(&range_start)?, tz);
                    let end_utc = shared::local_to_utc(shared::value_as_datetime(&range_end)?, tz);
                    range_start = Value::Datetime(start_utc);
                    range_end = Value::Datetime(end_utc);
                    label_source = Value::Datetime(shared::utc_to_local(start_utc, tz));
                }
            }

            // special case weeks because babel is broken *and*
            // ubuntu reverted a change so it's also inconsistent
            let label = match first_week_day {
                Some(first_week_day) => shared::format_group_label(&granularity, &value, Some(first_week_day))?,
                None if field_is_datetime => shared::format_group_label(&granularity, &label_source, None)?,
                None => shared::format_group_label(&granularity, &value, None)?,
            };

            let start_str = shared::value_strftime(&range_start, fmt)?;
            let end_str = shared::value_strftime(&range_end, fmt)?;
            let additional_domain = Domain::condition(field_name.as_str(), ">=", Value::from(start_str.clone()))
                .and_(Domain::condition(field_name.as_str(), "<", Value::from(end_str)));
            // TODO: date label should be created by the webclient.
            Ok((Value::Tuple(vec![Value::Str(start_str), Value::Str(label)]), additional_domain))
        }) as FormatterFuture
    }))
}

// ---------------------------------------------------------------------------
// _web_read_group_groupby_properties_formatter (models.py:1556).
// ---------------------------------------------------------------------------

method! {
    /// `_web_read_group_groupby_properties_formatter(groupby_spec, values)`
    /// (models.py:1556): the registered method; see [`groupby_formatter`]
    /// for why the body is a `todo!`.
    pub(crate) async fn web_read_group_groupby_properties_formatter(
        _recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        todo!(
            "TODO(port): models.py:1556 returns a formatter closure which cannot travel through \
             call (contract §13); internal callers use read_group::groupby_properties_formatter"
        )
    }
}

/// The body of `_web_read_group_groupby_properties_formatter`.
pub(crate) async fn groupby_properties_formatter(
    recs: &Records,
    groupby_spec: &str,
    values: &[Value],
) -> OdooResult<GroupbyFormatter> {
    if !groupby_spec.contains('.') {
        return Err(OdooError::internal("You must choose the property you want to group by."));
    }
    let (fullname, func) = match groupby_spec.split_once(':') {
        Some((fullname, func)) => (fullname.to_string(), Some(func.to_string())),
        None => (groupby_spec.to_string(), None),
    };
    let definition = recs.get_property_definition(&fullname).await?;
    let property_type = definition.get("type").and_then(Value::as_str).map(String::from);

    if property_type.as_deref() == Some("selection") {
        let options: Vec<Value> = definition
            .get("selection")
            .and_then(Value::as_slice)
            .unwrap_or(&[])
            .iter()
            .filter_map(|option| option.idx(0).cloned())
            .collect();

        return Ok(Box::new(move |value: &Value| {
            let fullname = fullname.clone();
            let options = options.clone();
            let value = value.clone();
            Box::pin(async move {
                if !value.is_truthy() {
                    // can not do ('selection', '=', False) because we might have
                    // option in database that does not exist anymore
                    let domain = Domain::condition(fullname.as_str(), "=", v!(false))
                        .or_(Domain::condition(fullname.as_str(), "not in", Value::from_vec(options)));
                    return Ok((value, domain));
                }
                Ok((value.clone(), Domain::condition(fullname.as_str(), "=", value)))
            }) as FormatterFuture
        }));
    }

    if property_type.as_deref() == Some("many2one") {
        let comodel_name = definition.get("comodel").and_then(Value::as_str).unwrap_or_default().to_string();
        let all_groups: Vec<Value> = values.iter().filter(|value| value.is_truthy()).cloned().collect();
        let comodel = recs.env().model(&comodel_name);
        return Ok(Box::new(move |value: &Value| {
            let fullname = fullname.clone();
            let all_groups = all_groups.clone();
            let comodel = comodel.clone();
            let value = value.clone();
            Box::pin(async move {
                if !value.is_truthy() {
                    // can not only do ('many2one', '=', False) because we might
                    // have record in database that does not exist anymore
                    let domain = Domain::condition(fullname.as_str(), "=", v!(false))
                        .or_(Domain::condition(fullname.as_str(), "not in", Value::from_vec(all_groups)));
                    return Ok((value, domain));
                }
                let ids = ids_of(&value)?;
                let display_name = comodel.browse(ids).get("display_name").await?;
                Ok((
                    Value::Tuple(vec![value.clone(), display_name]),
                    Domain::condition(fullname.as_str(), "=", value),
                ))
            }) as FormatterFuture
        }));
    }

    if property_type.as_deref() == Some("many2many") {
        let comodel_name = definition.get("comodel").and_then(Value::as_str).unwrap_or_default().to_string();
        let all_groups: Vec<Value> = values.iter().filter(|value| value.is_truthy()).cloned().collect();
        let comodel = recs.env().model(&comodel_name);
        return Ok(Box::new(move |value: &Value| {
            let fullname = fullname.clone();
            let all_groups = all_groups.clone();
            let comodel = comodel.clone();
            let value = value.clone();
            Box::pin(async move {
                if !value.is_truthy() {
                    if all_groups.is_empty() {
                        return Ok((value, Domain::true_()));
                    }
                    // ['|', (fullname, '=', False), *AND(not in group) for
                    // group in all_groups]
                    let not_ins = all_groups
                        .iter()
                        .map(|group| Domain::condition(fullname.as_str(), "not in", group.clone()));
                    let domain = Domain::condition(fullname.as_str(), "=", v!(false)).or_(Domain::and_all(not_ins));
                    return Ok((value, domain));
                }
                let ids = ids_of(&value)?;
                let display_name = comodel.browse(ids).get("display_name").await?;
                Ok((
                    Value::Tuple(vec![value.clone(), display_name]),
                    Domain::condition(fullname.as_str(), "in", value),
                ))
            }) as FormatterFuture
        }));
    }

    if property_type.as_deref() == Some("tags") {
        let tags: Vec<(Value, Value)> = definition
            .get("tags")
            .and_then(Value::as_slice)
            .unwrap_or(&[])
            .iter()
            .filter_map(|tag| {
                let items = tag.as_slice()?;
                Some((items.first()?.clone(), Value::Tuple(items.to_vec())))
            })
            .collect();
        return Ok(Box::new(move |value: &Value| {
            let fullname = fullname.clone();
            let tags = tags.clone();
            let value = value.clone();
            Box::pin(async move {
                if !value.is_truthy() {
                    if tags.is_empty() {
                        return Ok((value, Domain::true_()));
                    }
                    let not_ins = tags
                        .iter()
                        .map(|(tag, _)| Domain::condition(fullname.as_str(), "not in", tag.clone()));
                    let domain = Domain::condition(fullname.as_str(), "=", v!(false)).or_(Domain::and_all(not_ins));
                    return Ok((value, domain));
                }
                // replace tag raw value with tuple of raw value, label and color
                let tag = tags
                    .iter()
                    .find(|(tag_value, _)| tag_value.py_eq(&value))
                    .map(|(_, tuple)| tuple.clone())
                    .unwrap_or(Value::Null);
                Ok((tag, Domain::condition(fullname.as_str(), "in", value)))
            }) as FormatterFuture
        }));
    }

    if property_type.as_deref() == Some("date") || property_type.as_deref() == Some("datetime") {
        let func = func
            .ok_or_else(|| OdooError::internal("a granularity is required on a date/datetime property groupby"))?;
        let interval = READ_GROUP_TIME_GRANULARITY
            .get(func.as_str())
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("{func:?} isn't a valid granularity")))?;
        let fmt = shared::server_format(property_type.as_deref() == Some("datetime"));
        let first_week_day = if func == "week" {
            Some(shared::lang_week_start(recs).await?)
        } else {
            None
        };
        return Ok(Box::new(move |value: &Value| {
            let fullname = fullname.clone();
            let func = func.clone();
            let interval = interval.clone();
            let first_week_day = first_week_day;
            let value = value.clone();
            Box::pin(async move {
                if !value.is_truthy() {
                    return Ok((v!(false), Domain::condition(fullname.as_str(), "=", v!(false))));
                }
                let start = if func == "week" {
                    // the value is the first day of the week (based on local)
                    value.clone()
                } else {
                    shared::value_start_of(&value, &func)?
                };
                let end = shared::value_add_interval(&start, &interval)?;
                let label = shared::format_group_label(&func, &value, first_week_day)?;
                let value_str = shared::value_strftime(&value, fmt)?;
                let start_str = Value::from(shared::value_strftime(&start, fmt)?);
                let end_str = Value::from(shared::value_strftime(&end, fmt)?);
                let domain = Domain::condition(fullname.as_str(), ">=", start_str)
                    .and_(Domain::condition(fullname.as_str(), "<", end_str));
                Ok((Value::Tuple(vec![Value::Str(value_str), Value::Str(label)]), domain))
            }) as FormatterFuture
        }));
    }

    // lambda value: (value, Domain(fullname, '=', value))
    let fullname = fullname.clone();
    Ok(Box::new(move |value: &Value| {
        let fullname = fullname.clone();
        let value = value.clone();
        Box::pin(async move {
            Ok((value.clone(), Domain::condition(fullname.as_str(), "=", value)))
        }) as FormatterFuture
    }))
}

/// The ids of a relational groupby value (one id, or the list of ids of a
/// many2many/property value).
fn ids_of(value: &Value) -> OdooResult<Vec<Id>> {
    match value {
        Value::Array(items) | Value::Tuple(items) => items.iter().map(Id::from_value).collect(),
        _ => Ok(vec![Id::from_value(value)?]),
    }
}

// ---------------------------------------------------------------------------
// read_progress_bar (models.py:1648).
// ---------------------------------------------------------------------------

method! {
    /// `read_progress_bar(domain, group_by, progress_bar)` (models.py:1648):
    /// the data needed by the kanban column progressbars (the registered
    /// method).
    pub(crate) async fn read_progress_bar(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let group_by: String = p.get("group_by", String::new())?;
        let progress_bar: Object = p.get("progress_bar", Object::new())?;
        p.done()?;
        let result = read_progress_bar_impl(recs, &domain, &group_by, &progress_bar).await?;
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The body of `read_progress_bar`.
async fn read_progress_bar_impl(
    recs: &Records,
    domain: &Value,
    group_by: &str,
    progress_bar: &Object,
) -> OdooResult<Object> {
    let groups: Vec<Object> = {
        // Python: `self.formatted_read_group(domain, [group_by,
        // progress_bar['field']], ['__count'])` — formatted_read_group is
        // defined in the first part of the Python file (unit web-base-1);
        // once it lands, replace this with a dynamic
        // `recs.call("formatted_read_group", ...)` and decode its list of
        // dicts.
        let _ = (recs, domain, group_by, progress_bar);
        todo!("TODO(port): models.py:1676 uses formatted_read_group (unit web-base-1)")
    };
    #[allow(unreachable_code)]
    {
        let groups = groups;
        let field_name = progress_bar
            .get("field")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let colors: Vec<String> = progress_bar
            .get("colors")
            .and_then(Value::as_object)
            .map(|colors| colors.keys().cloned().collect())
            .unwrap_or_default();

        // result = defaultdict(lambda: dict.fromkeys(progress_bar['colors'], 0)),
        // insertion-ordered (Python defaultdict)
        let mut result: Vec<(String, Object)> = Vec::new();

        // formatted_read_group produces the same group_by keys the kanban
        // client uses to look up progress bar counts, so the two sides match
        // for every field type (m2o, selection, date granularities, ...).
        for group in &groups {
            let Some(field_value) = group.get(&field_name) else {
                continue;
            };
            let Some(field_value_key) = field_value.as_str() else {
                continue;
            };
            if !colors.iter().any(|color| color == field_value_key) {
                continue;
            }
            let group_by_value = adapt(group.get(group_by).unwrap_or(&Value::Null)).to_string();
            let entry = match result.iter_mut().find(|(key, _)| *key == group_by_value) {
                Some((_, entry)) => entry,
                None => {
                    let entry = colors.iter().map(|color| (color.clone(), Value::Int(0))).collect::<Object>();
                    result.push((group_by_value, entry));
                    let Some((_, entry)) = result.last_mut() else { unreachable!() };
                    entry
                }
            };
            let count = entry.get(field_value_key).and_then(Value::as_i64).unwrap_or(0)
                + group.get("__count").and_then(Value::as_i64).unwrap_or(0);
            entry.insert(field_value_key.to_string(), Value::Int(count));
        }

        let mut result_object = Object::new();
        for (group_by_value, counts) in result {
            result_object.insert(group_by_value, Value::Object(counts));
        }
        Ok(result_object)
    }
}

/// `adapt(value)` (models.py:1666): the first element of a tuple value,
/// else the value itself.
fn adapt(value: &Value) -> Value {
    match value {
        Value::Tuple(items) if !items.is_empty() => items[0].clone(),
        _ => value.clone(),
    }
}

#[cfg(test)]
#[path = "read_group/tests.rs"]
mod tests;
