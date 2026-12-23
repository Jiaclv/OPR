//! Port of the search-panel part of `odoo/addons/web/models/models.py`
//! (unit web-base-2, Python lines 1687-2237): `_search_panel_field_image`,
//! `_search_panel_domain_image`, `_search_panel_global_counters`,
//! `_search_panel_sanitized_parent_hierarchy`, `_search_panel_selection_range`,
//! `search_panel_select_range` and `search_panel_select_multi_range`.
//!
//! `formatted_read_group` (unit web-base-1) is reached by
//! `_search_panel_domain_image`: that call site is a `todo!` until the first
//! part of the extension lands. The pure cores
//! ([`global_counters_impl`], [`sanitized_parent_hierarchy_impl`]) are
//! unit-tested without a database.

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{FieldArgs, FieldType};
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;

use super::shared::SEARCH_PANEL_ERROR_MESSAGE;

/// The image of a field: `[(id, values)]`, Python's `{id: {'id': id,
/// 'display_name': ..., '__count'?: ...}}` (`Value` is not `Hash`, so the
/// port keeps the insertion-ordered pairs of Python's dict).
pub(crate) type DomainImage = Vec<(Value, Object)>;

fn image_get<'a>(image: &'a DomainImage, id: &Value) -> Option<&'a Object> {
    image.iter().find(|(key, _)| key.py_eq(id)).map(|(_, values)| values)
}

fn image_values(image: &DomainImage) -> Vec<Object> {
    image.iter().map(|(_, values)| values.clone()).collect()
}

fn image_ids(image: &DomainImage) -> Vec<Value> {
    image.iter().map(|(id, _)| id.clone()).collect()
}

/// The decoded list of dicts of a `search_read` result (`Value`).
fn value_to_objects(value: Value) -> OdooResult<Vec<Object>> {
    match value {
        Value::Null => Ok(Vec::new()),
        Value::Array(items) => items
            .into_iter()
            .map(|item| match item {
                Value::Object(object) => Ok(object),
                other => Err(OdooError::internal(format!(
                    "search_read must return dicts, got {}",
                    other.py_repr()
                ))),
            })
            .collect(),
        other => Err(OdooError::internal(format!(
            "search_read must return a list, got {}",
            other.py_repr()
        ))),
    }
}

/// The dicts of an argument bound as `Vec<Value>` (Python passes a list of
/// dicts; the port's `FromValue` has no `Vec<Object>`).
fn values_to_objects(items: Vec<Value>) -> OdooResult<Vec<Object>> {
    items
        .into_iter()
        .map(|item| match item {
            Value::Object(object) => Ok(object),
            other => Err(OdooError::internal(format!(
                "expected a list of dicts, got {}",
                other.py_repr()
            ))),
        })
        .collect()
}

/// The legacy domain list of a `Domain` (what `search` / `search_count`
/// accept, and what the `**kwargs` of the methods carry).
fn legacy(domain: &Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// `bool(kwargs.get(key))`.
fn kw_truthy(kwargs: &Object, key: &str) -> bool {
    kwargs.get(key).map(Value::is_truthy).unwrap_or(false)
}

/// `json.dumps(group_id)` (Python keeps the shapes the client computes the
/// `group_domain` keys with: `", "` between the items of an array).
fn py_json_dumps(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(true) => "true".to_string(),
        Value::Bool(false) => "false".to_string(),
        Value::Int(n) => n.to_string(),
        Value::Float(x) => odoo::value::py_float_repr(*x),
        Value::Str(s) => serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\"")),
        Value::Array(items) | Value::Tuple(items) => format!(
            "[{}]",
            items.iter().map(py_json_dumps).collect::<Vec<_>>().join(", ")
        ),
        other => other.to_json().to_string(),
    }
}

/// The `*args` tail must be empty (Python binds every argument as a
/// keyword; a positional tail is a `TypeError`).
fn p_check_no_positional(rest_args: &[Value]) -> OdooResult<()> {
    if rest_args.is_empty() {
        Ok(())
    } else {
        Err(OdooError::internal(format!(
            "got unexpected positional argument(s): {}",
            rest_args.iter().map(|v| v.py_repr()).collect::<Vec<_>>().join(", ")
        )))
    }
}

// ---------------------------------------------------------------------------
// _search_panel_field_image (models.py:1687).
// ---------------------------------------------------------------------------

method! {
    /// `_search_panel_field_image(field_name, **kwargs)` (models.py:1687):
    /// the values in the image of the provided domain by field_name (the
    /// registered method).
    pub(crate) async fn search_panel_field_image(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let (rest_args, kw) = p.remaining();
        p_check_no_positional(&rest_args)?;
        let image = field_image_impl(recs, &field_name, &kw).await?;
        Ok(Ret::Value(Value::from_vec(image_values(&image).into_iter().map(Value::Object))))
    }
}

/// The body of `_search_panel_field_image`.
async fn field_image_impl(recs: &Records, field_name: &str, kwargs: &Object) -> OdooResult<DomainImage> {
    let enable_counters = kw_truthy(kwargs, "enable_counters");
    let only_counters = kw_truthy(kwargs, "only_counters");
    let empty = v!([]);
    let extra_domain = Domain::new(kwargs.get("extra_domain").unwrap_or(&empty))?;
    let no_extra = extra_domain.is_true();
    let model_domain = Domain::new(kwargs.get("model_domain").unwrap_or(&empty))?;
    let count_domain = model_domain.clone().and_(extra_domain);

    let limit = kwargs.get("limit").and_then(Value::as_i64);
    let set_limit = kw_truthy(kwargs, "set_limit");

    if only_counters {
        return domain_image_impl(recs, field_name, &count_domain, true, None).await;
    }

    let model_domain_image = domain_image_impl(
        recs,
        field_name,
        &model_domain,
        enable_counters && no_extra,
        if set_limit { limit } else { None },
    )
    .await?;
    if enable_counters && !no_extra {
        let count_domain_image = domain_image_impl(recs, field_name, &count_domain, true, None).await?;
        let mut model_domain_image = model_domain_image;
        for (id, values) in model_domain_image.iter_mut() {
            let count = image_get(&count_domain_image, id)
                .and_then(|element| element.get("__count").and_then(Value::as_i64))
                .unwrap_or(0);
            values.insert("__count".to_string(), Value::Int(count));
        }
        return Ok(model_domain_image);
    }
    Ok(model_domain_image)
}

// ---------------------------------------------------------------------------
// _search_panel_domain_image (models.py:1741).
// ---------------------------------------------------------------------------

method! {
    /// `_search_panel_domain_image(field_name, domain, set_count=False,
    /// limit=None)` (models.py:1741): the values in the image of the
    /// provided domain by field_name (the registered method).
    pub(crate) async fn search_panel_domain_image(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let domain: Value = p.get("domain", v!([]))?;
        let set_count: bool = p.get("set_count", false)?;
        let limit: Option<i64> = p.opt("limit")?;
        p.done()?;
        let domain = Domain::new(&domain)?;
        let image = domain_image_impl(recs, &field_name, &domain, set_count, limit).await?;
        Ok(Ret::Value(Value::from_vec(image_values(&image).into_iter().map(Value::Object))))
    }
}

/// The body of `_search_panel_domain_image`.
async fn domain_image_impl(
    recs: &Records,
    field_name: &str,
    domain: &Domain,
    set_count: bool,
    limit: Option<i64>,
) -> OdooResult<DomainImage> {
    let field = recs.class().get_field(field_name)?;
    let is_relational = matches!(field.ty, FieldType::Many2one | FieldType::Many2many);

    // the label of a selection value comes from `fields_get`; the relational
    // groups arrive already formatted as (id, display_name) pairs
    let selection_labels: Vec<(String, String)> = if is_relational {
        Vec::new()
    } else {
        // field type is selection: see doc above
        let descriptions = recs.fields_get(Some(&[field_name.to_string()]), Some(&["selection".to_string()])).await?;
        let description = descriptions
            .get(field_name)
            .ok_or_else(|| OdooError::internal(format!("fields_get did not describe {field_name:?}")))?;
        description
            .get("selection")
            .and_then(Value::as_slice)
            .unwrap_or(&[])
            .iter()
            .filter_map(|pair| {
                let value = pair.idx(0).and_then(Value::as_str)?.to_string();
                let label = pair.idx(1).and_then(Value::as_str)?.to_string();
                Some((value, label))
            })
            .collect()
    };

    let domain = domain.clone().and_(Domain::condition(field_name, "!=", v!(false)));
    // Python: `self.with_context(read_group_expand=True).formatted_read_group(
    //     domain, [field_name], ['__count'], limit=limit)` —
    // formatted_read_group is defined in the first part of the Python file
    // (unit web-base-1) and reached through the method chain.
    let ret = recs
        .with_context(vals!({"read_group_expand": true}))
        .call(
            "formatted_read_group",
            &[
                crate::models::base::group::domain_to_value(&domain),
                v!([field_name]),
                v!(["__count"]),
            ],
            &vals!({"limit": limit.map(Value::Int).unwrap_or(Value::Null)}),
        )
        .await?;
    let groups = match ret {
        Ret::Value(value) => value,
        _ => return Err(OdooError::internal("formatted_read_group() did not return a value")),
    };
    let groups = value_to_objects(groups)?;

    let mut image: DomainImage = Vec::new();
    for group in groups {
        let Some(value) = group.get(field_name).cloned() else {
            continue;
        };
        if !value.is_truthy() {
            // value hidden by a record rule or archived
            continue;
        }
        let (id, display_name) = if is_relational {
            // group_id_name(value): the (id, display_name) pair, as-is
            match value.as_slice() {
                Some(items) if items.len() == 2 => (items[0].clone(), items[1].clone()),
                _ => {
                    return Err(OdooError::internal(format!(
                        "the formatted group value of {field_name:?} is not an (id, display_name) pair"
                    )))
                }
            }
        } else {
            let value_str = value.as_str().unwrap_or_default().to_string();
            let label = selection_labels
                .iter()
                .find(|(key, _)| *key == value_str)
                .map(|(_, label)| label.clone())
                .unwrap_or_default();
            (value.clone(), Value::Str(label))
        };
        let mut values = Object::new();
        values.insert("id".to_string(), id.clone());
        values.insert("display_name".to_string(), display_name);
        if set_count {
            values.insert("__count".to_string(), group.get("__count").cloned().unwrap_or(Value::Int(0)));
        }
        image.push((id, values));
    }
    Ok(image)
}

// ---------------------------------------------------------------------------
// _search_panel_global_counters (models.py:1791).
// ---------------------------------------------------------------------------

method! {
    /// `_search_panel_global_counters(values_range, parent_name)`
    /// (models.py:1791): transform the (local) counts into global counts
    /// (local count + children local counts), in place (the registered
    /// method).
    pub(crate) async fn search_panel_global_counters(
        _recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values_range: Object = p.get("values_range", Object::new())?;
        let parent_name: String = p.get("parent_name", String::new())?;
        p.done()?;
        // the ids travel as the dict keys (strings over the dynamic call);
        // each values dict carries its own 'id'
        let mut range: Vec<(Value, Object)> = values_range
            .iter()
            .map(|(key, values)| {
                let id = values
                    .get("id")
                    .cloned()
                    .unwrap_or_else(|| Value::Str(key.clone()));
                let values = values.as_object().cloned().unwrap_or_default();
                (id, values)
            })
            .collect();
        global_counters_impl(&mut range, &parent_name)?;
        let mut result = Object::new();
        for (id, values) in range {
            result.insert(id.to_string(), Value::Object(values));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The body of `_search_panel_global_counters` (pure).
pub(crate) fn global_counters_impl(values_range: &mut [(Value, Object)], parent_name: &str) -> OdooResult<()> {
    // local_counters = LazyDict(lambda id: values_range[id]['__count']): the
    // initial (local) counts, saved before they could be changed below
    let local_counters: Vec<(Value, i64)> = values_range
        .iter()
        .map(|(id, values)| (id.clone(), values.get("__count").and_then(Value::as_i64).unwrap_or(0)))
        .collect();
    let ids: Vec<Value> = values_range.iter().map(|(id, _)| id.clone()).collect();

    for id in ids {
        let count = local_counters
            .iter()
            .find(|(key, _)| key.py_eq(&id))
            .map(|(_, count)| *count)
            .unwrap_or(0);
        // here count is the initial value = local count set on values
        if count != 0 {
            let mut parent_id = values_range
                .iter()
                .find(|(key, _)| key.py_eq(&id))
                .and_then(|(_, values)| values.get(parent_name).cloned())
                .unwrap_or(Value::Bool(false));
            while parent_id.is_truthy() {
                let Some((_, values)) = values_range.iter_mut().find(|(key, _)| key.py_eq(&parent_id)) else {
                    return Err(OdooError::internal(format!(
                        "search_panel_global_counters: parent {} is not in the values range",
                        parent_id.py_repr()
                    )));
                };
                let current = values.get("__count").and_then(Value::as_i64).unwrap_or(0);
                values.insert("__count".to_string(), Value::Int(current + count));
                parent_id = values.get(parent_name).cloned().unwrap_or(Value::Bool(false));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// _search_panel_sanitized_parent_hierarchy (models.py:1823).
// ---------------------------------------------------------------------------

method! {
    /// `_search_panel_sanitized_parent_hierarchy(records, parent_name, ids)`
    /// (models.py:1823): filter the provided list of records so that the
    /// resulting sublist is closed for the parent relation, only holds
    /// ancestors of ``ids`` and is maximal (the registered method).
    pub(crate) async fn search_panel_sanitized_parent_hierarchy(
        _recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let records: Vec<Value> = p.get("records", Vec::new())?;
        let parent_name: String = p.get("parent_name", String::new())?;
        let ids: Vec<Value> = p.get("ids", Vec::new())?;
        p.done()?;
        let records = values_to_objects(records)?;
        let kept = sanitized_parent_hierarchy_impl(&records, &parent_name, &ids);
        Ok(Ret::Value(Value::from_vec(kept.into_iter().map(Value::Object))))
    }
}

/// The body of `_search_panel_sanitized_parent_hierarchy` (pure). The
/// records have the form `{ 'id': id, parent_name: False or (id,
/// display_name), ... }`.
pub(crate) fn sanitized_parent_hierarchy_impl(
    records: &[Object],
    parent_name: &str,
    ids: &[Value],
) -> Vec<Object> {
    let get_parent_id = |record: &Object| -> Value {
        match record.get(parent_name) {
            Some(value) if value.is_truthy() => value.idx(0).cloned().unwrap_or(Value::Bool(false)),
            _ => Value::Bool(false),
        }
    };
    // allowed_records = {record['id']: record for record in records} (the
    // last occurrence of an id wins, like a dict comprehension)
    let allowed = |record_id: &Value| -> Option<&Object> {
        records
            .iter()
            .rev()
            .find(|record| record.get("id").map(|id| id.py_eq(record_id)).unwrap_or(false))
    };
    let known_status = |kept: &[(Value, bool)], record_id: &Value| -> Option<bool> {
        kept.iter().find(|(key, _)| key.py_eq(record_id)).map(|(_, status)| *status)
    };

    let mut records_to_keep: Vec<(Value, bool)> = Vec::new();
    for id in ids {
        let mut record_id = id.clone();
        let mut ancestor_chain: Vec<Value> = Vec::new();
        let mut chain_is_fully_included = true;
        while chain_is_fully_included && record_id.is_truthy() {
            if let Some(known_status) = known_status(&records_to_keep, &record_id) {
                // the record and its known ancestors have already been
                // considered
                chain_is_fully_included = known_status;
                break;
            }
            match allowed(&record_id) {
                Some(record) => {
                    ancestor_chain.push(record_id.clone());
                    record_id = get_parent_id(record);
                }
                None => {
                    chain_is_fully_included = false;
                }
            }
        }
        for record_id in ancestor_chain {
            records_to_keep.push((record_id, chain_is_fully_included));
        }
    }

    // we keep initial order
    records
        .iter()
        .filter(|record| {
            record
                .get("id")
                .map(|id| known_status(&records_to_keep, id) == Some(true))
                .unwrap_or(false)
        })
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// _search_panel_selection_range (models.py:1874).
// ---------------------------------------------------------------------------

method! {
    /// `_search_panel_selection_range(field_name, **kwargs)` (models.py:1874):
    /// the values of a field of type selection, possibly enriched with
    /// counts (the registered method).
    pub(crate) async fn search_panel_selection_range(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let (rest_args, mut kw) = p.remaining();
        p_check_no_positional(&rest_args)?;
        kw.shift_remove("model_domain");
        kw.shift_remove("extra_domain");
        let values = selection_range_impl(recs, &field_name, None, None, &kw).await?;
        Ok(Ret::Value(Value::from_vec(values.into_iter().map(Value::Object))))
    }
}

/// The body of `_search_panel_selection_range`; ``model_domain`` and
/// ``extra_domain`` are passed explicitly by the two `search_panel_*`
/// callers (Python forwards them as keyword arguments, which take
/// precedence over the same keys of ``kwargs``).
async fn selection_range_impl(
    recs: &Records,
    field_name: &str,
    model_domain: Option<&Domain>,
    extra_domain: Option<&Domain>,
    kwargs: &Object,
) -> OdooResult<Vec<Object>> {
    let enable_counters = kw_truthy(kwargs, "enable_counters");
    let expand = kw_truthy(kwargs, "expand");

    let mut domain_image: Option<DomainImage> = None;
    if enable_counters || !expand {
        let mut kw = kwargs.clone();
        kw.insert("only_counters".to_string(), Value::Bool(expand));
        if let Some(model_domain) = model_domain {
            kw.insert("model_domain".to_string(), legacy(model_domain));
        }
        if let Some(extra_domain) = extra_domain {
            kw.insert("extra_domain".to_string(), legacy(extra_domain));
        }
        domain_image = Some(field_image_impl(recs, field_name, &kw).await?);
    }

    if !expand {
        return Ok(domain_image.as_ref().map(image_values).unwrap_or_default());
    }

    let descriptions = recs.fields_get(Some(&[field_name.to_string()]), None).await?;
    let selection: Vec<Value> = descriptions
        .get(field_name)
        .and_then(|description| description.get("selection").and_then(Value::as_slice))
        .map(<[Value]>::to_vec)
        .unwrap_or_default();

    let mut selection_range: Vec<Object> = Vec::new();
    for pair in &selection {
        let Some(value) = pair.idx(0).cloned() else {
            continue;
        };
        let label = pair.idx(1).cloned().unwrap_or(Value::Null);
        let mut values = Object::new();
        values.insert("id".to_string(), value.clone());
        values.insert("display_name".to_string(), label);
        if enable_counters {
            let count = domain_image
                .as_ref()
                .and_then(|image| image_get(image, &value))
                .and_then(|element| element.get("__count").and_then(Value::as_i64))
                .unwrap_or(0);
            values.insert("__count".to_string(), Value::Int(count));
        }
        selection_range.push(values);
    }
    Ok(selection_range)
}

// ---------------------------------------------------------------------------
// search_panel_select_range (models.py:1923).
// ---------------------------------------------------------------------------

method! {
    /// `search_panel_select_range(field_name, **kwargs)` (models.py:1923):
    /// the possible values of the field field_name (case select="one"),
    /// possibly with counters, and the parent field used to hierarchize
    /// them (the registered method).
    pub(crate) async fn search_panel_select_range(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let (rest_args, kw) = p.remaining();
        p_check_no_positional(&rest_args)?;
        let result = select_range_impl(recs, &field_name, &kw).await?;
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The selection description of `ir.model.fields.ttype` (the type names the
/// error message shows).
fn ttype_selection(recs: &Records) -> OdooResult<Vec<(String, String)>> {
    let model_fields = recs.model("ir.model.fields");
    let field = model_fields
        .class()
        .field("ttype")
        .ok_or_else(|| OdooError::internal("ir.model.fields has no ttype field"))?;
    match &field.args {
        FieldArgs::Selection { selection: Some(odoo_orm::fields::SelectionSpec::Static(pairs)), .. } => {
            Ok(pairs.clone())
        }
        _ => Err(OdooError::internal(
            "ir.model.fields.ttype has no static selection to describe the field types",
        )),
    }
}

/// The body of `search_panel_select_range`.
async fn select_range_impl(recs: &Records, field_name: &str, kwargs: &Object) -> OdooResult<Object> {
    let field = recs.class().get_field(field_name)?;
    let supported_types = ["many2one", "selection", "many2many"];
    let field_type_name = field.ty.python_name();
    if !supported_types.contains(&field_type_name) {
        let types = ttype_selection(recs)?;
        let label = |type_name: &str| -> String {
            types
                .iter()
                .find(|(name, _)| name == type_name)
                .map(|(_, label)| label.clone())
                .unwrap_or_else(|| type_name.to_string())
        };
        let supported = supported_types.iter().map(|t| label(t)).collect::<Vec<_>>().join(", ");
        return Err(OdooError::user(format!(
            "Only types {supported} are supported for category (found type {})",
            label(field_type_name),
        )));
    }

    let empty = v!([]);
    let mut model_domain = Domain::new(kwargs.get("search_domain").unwrap_or(&empty))?;
    let mut extra_domain = Domain::new(kwargs.get("category_domain").unwrap_or(&empty))?
        .and_(Domain::new(kwargs.get("filter_domain").unwrap_or(&empty))?);
    model_domain = model_domain.optimize(recs).await?;
    extra_domain = extra_domain.optimize(recs).await?;

    if field.ty == FieldType::Selection {
        let values = selection_range_impl(recs, field_name, Some(&model_domain), Some(&extra_domain), kwargs).await?;
        let mut result = Object::new();
        result.insert("parent_field".to_string(), Value::Bool(false));
        result.insert("values".to_string(), Value::from_vec(values.into_iter().map(Value::Object)));
        return Ok(result);
    }

    let comodel_name = field.comodel().unwrap_or_default().to_string();
    let comodel = recs.model(&comodel_name).with_context(vals!({"hierarchical_naming": false}));
    let mut field_names = vec!["display_name".to_string()];
    let hierarchize_flag = kw_truthy(kwargs, "hierarchize");
    let mut parent_name: Option<String> = None;
    let hierarchize = if hierarchize_flag && comodel.class().fields.contains_key(comodel.class().parent_name()) {
        let parent = comodel.class().parent_name().to_string();
        parent_name = Some(parent.clone());
        field_names.push(parent);
        true
    } else {
        false
    };

    let mut comodel_domain = Domain::new(kwargs.get("comodel_domain").unwrap_or(&empty))?;
    let enable_counters = kw_truthy(kwargs, "enable_counters");
    let expand = kw_truthy(kwargs, "expand");
    let limit = kwargs.get("limit").and_then(Value::as_i64);
    let comodel_domain_truthy = !comodel_domain.is_true();

    let mut domain_image: Option<DomainImage> = None;
    if enable_counters || !expand {
        let mut kw = kwargs.clone();
        kw.insert("model_domain".to_string(), legacy(&model_domain));
        kw.insert("extra_domain".to_string(), legacy(&extra_domain));
        kw.insert("only_counters".to_string(), Value::Bool(expand));
        kw.insert(
            "set_limit".to_string(),
            Value::Bool(limit.is_some_and(|l| l != 0) && !(expand || hierarchize || comodel_domain_truthy)),
        );
        domain_image = Some(field_image_impl(recs, field_name, &kw).await?);
    }

    if !(expand || hierarchize || comodel_domain_truthy) {
        let values = domain_image.as_ref().map(image_values).unwrap_or_default();
        if limit.is_some_and(|l| l != 0) && values.len() == limit.unwrap_or_default() as usize {
            let mut result = Object::new();
            result.insert("error_msg".to_string(), Value::from(SEARCH_PANEL_ERROR_MESSAGE));
            return Ok(result);
        }
        let mut result = Object::new();
        result.insert(
            "parent_field".to_string(),
            parent_name.clone().map(Value::from).unwrap_or(Value::Bool(false)),
        );
        result.insert("values".to_string(), Value::from_vec(values.into_iter().map(Value::Object)));
        return Ok(result);
    }

    let image_element_ids = domain_image.as_ref().map(image_ids).unwrap_or_default();
    if !expand {
        let condition = if hierarchize {
            Domain::condition("id", "parent_of", Value::from_vec(image_element_ids.clone()))
        } else {
            Domain::condition("id", "in", Value::from_vec(image_element_ids.clone()))
        };
        comodel_domain = comodel_domain.and_(condition);
    }
    let comodel_records = value_to_objects(
        comodel
            .search_read(
                Some(&legacy(&comodel_domain)),
                Some(field_names.clone()),
                0,
                limit,
                None,
                Object::new(),
            )
            .await?,
    )?;

    let mut comodel_records = comodel_records;
    if hierarchize {
        let parent_name_str = parent_name.clone().unwrap_or_default();
        let ids: Vec<Value> = if expand {
            comodel_records.iter().filter_map(|record| record.get("id").cloned()).collect()
        } else {
            image_element_ids.clone()
        };
        comodel_records = sanitized_parent_hierarchy_impl(&comodel_records, &parent_name_str, &ids);
    }

    if limit.is_some_and(|l| l != 0) && comodel_records.len() == limit.unwrap_or_default() as usize {
        let mut result = Object::new();
        result.insert("error_msg".to_string(), Value::from(SEARCH_PANEL_ERROR_MESSAGE));
        return Ok(result);
    }

    let mut field_range: DomainImage = Vec::new();
    for record in comodel_records {
        let Some(record_id) = record.get("id").cloned() else {
            continue;
        };
        let mut values = Object::new();
        values.insert("id".to_string(), record_id.clone());
        values.insert("display_name".to_string(), record.get("display_name").cloned().unwrap_or(Value::Null));
        if hierarchize {
            // get_parent_id(record): the id of the (id, display_name) parent
            let parent_value = record
                .get(parent_name.as_deref().unwrap_or_default())
                .cloned()
                .unwrap_or(Value::Bool(false));
            let parent_id = if parent_value.is_truthy() {
                parent_value.idx(0).cloned().unwrap_or(Value::Bool(false))
            } else {
                Value::Bool(false)
            };
            values.insert(parent_name.clone().unwrap_or_default(), parent_id);
        }
        if enable_counters {
            let count = domain_image
                .as_ref()
                .and_then(|image| image_get(image, &record_id))
                .and_then(|element| element.get("__count").and_then(Value::as_i64))
                .unwrap_or(0);
            values.insert("__count".to_string(), Value::Int(count));
        }
        field_range.push((record_id, values));
    }

    if hierarchize && enable_counters {
        let parent_name_str = parent_name.clone().unwrap_or_default();
        global_counters_impl(&mut field_range, &parent_name_str)?;
    }

    let mut result = Object::new();
    result.insert(
        "parent_field".to_string(),
        parent_name.map(Value::from).unwrap_or(Value::Bool(false)),
    );
    result.insert(
        "values".to_string(),
        Value::from_vec(image_values(&field_range).into_iter().map(Value::Object)),
    );
    Ok(result)
}

// ---------------------------------------------------------------------------
// search_panel_select_multi_range (models.py:2064).
// ---------------------------------------------------------------------------

method! {
    /// `search_panel_select_multi_range(field_name, **kwargs)`
    /// (models.py:2064): the possible values of the field field_name (case
    /// select="multi"), possibly with counters and groups (the registered
    /// method).
    pub(crate) async fn search_panel_select_multi_range(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let (rest_args, kw) = p.remaining();
        p_check_no_positional(&rest_args)?;
        let result = select_multi_range_impl(recs, &field_name, &kw).await?;
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The `group_id_name` of the `group_by` field (Python defines one closure
/// per field type; the port resolves the (id, name) pair here). ``value``
/// is the value of the comodel record's group field.
async fn group_id_name(comodel: &Records, group_by: &str, value: &Value) -> OdooResult<(Value, Value)> {
    let field = comodel.class().get_field(group_by)?;
    let not_set = || Value::Str("Not Set".to_string());
    match field.ty {
        FieldType::Many2one => {
            // `def group_id_name(value): return value or (False, self.env._("Not Set"))`
            if value.is_truthy() {
                Ok((
                    value.idx(0).cloned().unwrap_or(Value::Bool(false)),
                    value.idx(1).cloned().unwrap_or(Value::Null),
                ))
            } else {
                Ok((Value::Bool(false), not_set()))
            }
        }
        FieldType::Selection => {
            let descriptions = comodel.fields_get(Some(&[group_by.to_string()]), None).await?;
            let selection: Vec<Value> = descriptions
                .get(group_by)
                .and_then(|description| description.get("selection").and_then(Value::as_slice))
                .map(<[Value]>::to_vec)
                .unwrap_or_default();
            if !value.is_truthy() {
                return Ok((Value::Bool(false), not_set()));
            }
            let label = selection
                .iter()
                .find(|pair| pair.idx(0).map(|key| key.py_eq(value)).unwrap_or(false))
                .and_then(|pair| pair.idx(1).cloned())
                .unwrap_or_else(not_set);
            Ok((value.clone(), label))
        }
        _ => {
            // `def group_id_name(value): return (value, value) if value else (False, ...)`
            if value.is_truthy() {
                Ok((value.clone(), value.clone()))
            } else {
                Ok((Value::Bool(false), not_set()))
            }
        }
    }
}

/// The body of `search_panel_select_multi_range`.
async fn select_multi_range_impl(recs: &Records, field_name: &str, kwargs: &Object) -> OdooResult<Object> {
    let field = recs.class().get_field(field_name)?;
    let supported_types = ["many2one", "many2many", "selection"];
    let field_type_name = field.ty.python_name();
    if !supported_types.contains(&field_type_name) {
        // Python formats the list with `str([...])`
        let supported = format!(
            "[{}]",
            supported_types.iter().map(|t| format!("'{t}'")).collect::<Vec<_>>().join(", ")
        );
        return Err(OdooError::user(format!(
            "Only types {supported} are supported for filter (found type {field_type_name})"
        )));
    }

    let empty = v!([]);
    let mut model_domain = Domain::new(kwargs.get("search_domain").unwrap_or(&empty))?;
    let mut extra_domain = Domain::new(kwargs.get("category_domain").unwrap_or(&empty))?
        .and_(Domain::new(kwargs.get("filter_domain").unwrap_or(&empty))?);
    model_domain = model_domain.optimize(recs).await?;
    extra_domain = extra_domain.optimize(recs).await?;

    if field.ty == FieldType::Selection {
        let values = selection_range_impl(recs, field_name, Some(&model_domain), Some(&extra_domain), kwargs).await?;
        let mut result = Object::new();
        result.insert("values".to_string(), Value::from_vec(values.into_iter().map(Value::Object)));
        return Ok(result);
    }

    let comodel_name = field.comodel().unwrap_or_default().to_string();
    let comodel = recs.model(&comodel_name).with_context(vals!({"hierarchical_naming": false}));
    let mut field_names = vec!["display_name".to_string()];
    let group_by = kwargs.get("group_by").and_then(Value::as_str).map(String::from);
    let limit = kwargs.get("limit").and_then(Value::as_i64);
    if let Some(group_by) = &group_by {
        comodel.class().get_field(group_by)?;
        field_names.push(group_by.clone());
    }

    let mut comodel_domain = Domain::new(kwargs.get("comodel_domain").unwrap_or(&empty))?;
    let enable_counters = kw_truthy(kwargs, "enable_counters");
    let expand = kw_truthy(kwargs, "expand");

    let limit_error = || {
        let mut result = Object::new();
        result.insert("error_msg".to_string(), Value::from(SEARCH_PANEL_ERROR_MESSAGE));
        result
    };

    if field.ty == FieldType::Many2many {
        if !expand {
            let domain_image = domain_image_impl(recs, field_name, &model_domain, false, limit).await?;
            let ids = image_ids(&domain_image);
            comodel_domain = comodel_domain.and_(Domain::condition("id", "in", Value::from_vec(ids)));
        }

        let mut comodel_records = value_to_objects(
            comodel
                .search_read(
                    Some(&legacy(&comodel_domain)),
                    Some(field_names.clone()),
                    0,
                    limit,
                    None,
                    Object::new(),
                )
                .await?,
        )?;
        if limit.is_some_and(|l| l != 0) && comodel_records.len() == limit.unwrap_or_default() as usize {
            return Ok(limit_error());
        }

        let group_domain = kwargs.get("group_domain").and_then(Value::as_object).cloned();
        let mut field_range: Vec<Object> = Vec::new();
        for record in comodel_records.drain(..) {
            let Some(record_id) = record.get("id").cloned() else {
                continue;
            };
            let mut values = Object::new();
            values.insert("id".to_string(), record_id.clone());
            values.insert("display_name".to_string(), record.get("display_name").cloned().unwrap_or(Value::Null));
            let mut group_id = Value::Bool(false);
            if let Some(group_by) = &group_by {
                let value = record.get(group_by).cloned().unwrap_or(Value::Null);
                let (id, name) = group_id_name(&comodel, group_by, &value).await?;
                group_id = id;
                values.insert("group_id".to_string(), group_id.clone());
                values.insert("group_name".to_string(), name);
            }

            if enable_counters {
                let mut search_count_domain = model_domain
                    .clone()
                    .and_(Domain::condition(field_name, "in", record_id.clone()))
                    .and_(extra_domain.clone());
                if let (Some(_group_by), Some(group_domain)) = (&group_by, &group_domain) {
                    let key = py_json_dumps(&group_id);
                    if let Some(group_leaf) = group_domain.get(&key) {
                        search_count_domain = search_count_domain.and_(Domain::new(group_leaf)?);
                    }
                }
                let count = recs.search_count(&legacy(&search_count_domain), None).await?;
                values.insert("__count".to_string(), Value::Int(count));
            }
            field_range.push(values);
        }

        let mut result = Object::new();
        result.insert("values".to_string(), Value::from_vec(field_range.into_iter().map(Value::Object)));
        return Ok(result);
    }

    if field.ty == FieldType::Many2one {
        let mut domain_image: Option<DomainImage> = None;
        if enable_counters || !expand {
            let mut extra_domain = extra_domain.clone();
            extra_domain = extra_domain.and_(Domain::new(kwargs.get("group_domain").unwrap_or(&empty))?);
            let mut kw = kwargs.clone();
            kw.insert("model_domain".to_string(), legacy(&model_domain));
            kw.insert("extra_domain".to_string(), legacy(&extra_domain));
            kw.insert("only_counters".to_string(), Value::Bool(expand));
            let comodel_domain_truthy = !comodel_domain.is_true();
            kw.insert(
                "set_limit".to_string(),
                Value::Bool(limit.is_some_and(|l| l != 0) && !(expand || group_by.is_some() || comodel_domain_truthy)),
            );
            domain_image = Some(field_image_impl(recs, field_name, &kw).await?);
        }

        let comodel_domain_truthy = !comodel_domain.is_true();
        if !(expand || group_by.is_some() || comodel_domain_truthy) {
            let values = domain_image.as_ref().map(image_values).unwrap_or_default();
            if limit.is_some_and(|l| l != 0) && values.len() == limit.unwrap_or_default() as usize {
                return Ok(limit_error());
            }
            let mut result = Object::new();
            result.insert("values".to_string(), Value::from_vec(values.into_iter().map(Value::Object)));
            return Ok(result);
        }

        if !expand {
            let ids = domain_image.as_ref().map(image_ids).unwrap_or_default();
            comodel_domain = comodel_domain.and_(Domain::condition("id", "in", Value::from_vec(ids)));
        }
        let mut comodel_records = value_to_objects(
            comodel
                .search_read(
                    Some(&legacy(&comodel_domain)),
                    Some(field_names.clone()),
                    0,
                    limit,
                    None,
                    Object::new(),
                )
                .await?,
        )?;
        if limit.is_some_and(|l| l != 0) && comodel_records.len() == limit.unwrap_or_default() as usize {
            return Ok(limit_error());
        }

        let mut field_range: Vec<Object> = Vec::new();
        for record in comodel_records.drain(..) {
            let Some(record_id) = record.get("id").cloned() else {
                continue;
            };
            let mut values = Object::new();
            values.insert("id".to_string(), record_id.clone());
            values.insert("display_name".to_string(), record.get("display_name").cloned().unwrap_or(Value::Null));

            if let Some(group_by) = &group_by {
                let value = record.get(group_by).cloned().unwrap_or(Value::Null);
                let (group_id, group_name) = group_id_name(&comodel, group_by, &value).await?;
                values.insert("group_id".to_string(), group_id);
                values.insert("group_name".to_string(), group_name);
            }

            if enable_counters {
                let count = domain_image
                    .as_ref()
                    .and_then(|image| image_get(image, &record_id))
                    .and_then(|element| element.get("__count").and_then(Value::as_i64))
                    .unwrap_or(0);
                values.insert("__count".to_string(), Value::Int(count));
            }

            field_range.push(values);
        }

        let mut result = Object::new();
        result.insert("values".to_string(), Value::from_vec(field_range.into_iter().map(Value::Object)));
        return Ok(result);
    }

    // Python: assert False, "unreachable"
    Err(OdooError::internal("unreachable"))
}

#[cfg(test)]
#[path = "search_panel/tests.rs"]
mod tests;
