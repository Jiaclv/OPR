//! Port of `odoo/addons/base/models/ir_exports.py` (unit base-ir-misc).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method; // the method! macro (crate-root #[macro_export])
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// IrExports (ir_exports.py:9-157)
// ---------------------------------------------------------------------------

/// `ir.exports` (a `models.Model`): saved exports.
pub struct IrExports;

impl ModelDef for IrExports {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.exports").description("Exports").order("name, id")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Export Name"),
            FieldDef::char("resource").index(true),
            FieldDef::one2many("export_fields", "ir.exports.line", "export_id")
                .string("Export ID")
                .copy(true),
            // Python: fields.Many2many('res.lang', ...) without an explicit
            // relation -- the implicit naming of fields_relational.py
            // (_setup_relation) is `'%s_%s_rel' % sorted([model._table,
            // comodel._table])`, with `{model._table}_id` / `{comodel._table}_id`
            // as columns.
            FieldDef::many2many("export_language_ids", "res.lang", "ir_exports_res_lang_rel", "ir_exports_id", "res_lang_id")
                .string("Languages")
                .help(
                    "Each translatable field of the template is exported with one extra column per selected \
                     language, using the import convention (field@lang).",
                ),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_property_fields", _get_property_fields).model(),
            Method::new("_get_fields_info", _get_fields_info).model(),
            Method::new("_graft_subfields", _graft_subfields).model(),
        ]
    }
}

/// The body of `_get_property_fields` (ir_exports.py:23): return property
/// fields existing for the `domain`.
///
/// Python ends with `target_model.search_fetch(domain_definition, ...)`;
/// the port's `search_fetch` takes a legacy domain `Value`, which cannot
/// carry the `('id', 'in', subselect)` SQL leaf, so the search runs through
/// `_search` and the records are browsed from the result ids (the
/// `definition_record_field` / `display_name` values are then fetched by the
/// reads below, with the same access checks).
async fn _get_property_fields_impl(
    recs: &Records,
    fields: &Object,
    model: &str,
    domain: Option<&Value>,
) -> OdooResult<Object> {
    let mut property_fields = Object::new();
    let model_recs = recs.env().model(model);
    for (fname, field) in fields {
        if field.get("type").and_then(Value::as_str) != Some("properties") {
            continue;
        }
        let definition_record = field
            .get("definition_record")
            .and_then(Value::as_str)
            .ok_or_else(|| OdooError::internal(format!("field {fname:?} has no 'definition_record'")))?;
        let definition_record_field = field
            .get("definition_record_field")
            .and_then(Value::as_str)
            .ok_or_else(|| OdooError::internal(format!("field {fname:?} has no 'definition_record_field'")))?;

        // sudo(): user may lack access to property definition model
        let comodel = model_recs
            .class()
            .field(definition_record)
            .and_then(FieldDef::comodel)
            .ok_or_else(|| {
                OdooError::internal(format!("field {definition_record:?} of {model:?} has no comodel_name"))
            })?
            .to_string();
        let target_model = recs.env().model(&comodel).sudo(true);
        let mut domain_definition = vec![Domain::condition(definition_record_field, "!=", v!(false))];
        // Depends of the records selected to avoid showing useless Properties
        if let Some(domain) = domain.filter(|domain| domain.is_truthy()) {
            let subquery = model_recs
                .with_context(vals! {"active_test": false})
                ._search(&Domain::new(domain)?, 0, None, None, true, false)
                .await?;
            let field_to_get = subquery.table().get_field_sql(definition_record).await?;
            domain_definition.push(Domain::condition("id", "in", subquery.subselect(&[field_to_get])?));
        }

        // Python: search_fetch(domain_definition, [definition_record_field,
        // 'display_name'], order='id') -- Avoid complex order.
        let definition_query = target_model
            ._search(&Domain::and_all(domain_definition), 0, None, Some("id"), true, false)
            .await?;
        let definition_records = target_model.browse(definition_query.get_result_ids().await?);

        for record in definition_records.iter() {
            let display_name = record.get("display_name").await?;
            let definitions = record.get(definition_record_field).await?;
            for definition in definitions.as_slice().unwrap_or(&Vec::new()) {
                // definition = {
                //     'name': 'aa34746a6851ee4e',
                //     'string': 'Partner',
                //     'type': 'many2one',
                //     'comodel': 'test_orm.partner',
                //     'default': [1337, 'Bob'],
                // }
                let definition_type = definition.get("type").and_then(Value::as_str).unwrap_or_default();
                let comodel_name = definition.get("comodel").and_then(Value::as_str);
                if definition_type == "separator"
                    || (matches!(definition_type, "many2one" | "many2many")
                        && comodel_name.map_or(true, |name| !recs.env().contains_model(name)))
                {
                    continue;
                }
                let definition_name = definition
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| OdooError::internal("property definition without a name"))?;
                let id_field = format!("{fname}.{definition_name}");
                let default_export_compatible = field
                    .get("default_export_compatible")
                    .cloned()
                    .unwrap_or(Value::Bool(false));
                let mut entry = vals! {
                    "type": definition_type,
                    // Python: Model.env._("%(property_string)s (%(parent_name)s)", ...)
                    "string": format!(
                        "{} ({})",
                        definition.get("string").and_then(Value::as_str).unwrap_or_default(),
                        display_name.to_string(),
                    ),
                    "default_export_compatible": default_export_compatible,
                };
                if matches!(definition_type, "many2one" | "many2many") {
                    entry.insert(
                        "relation".into(),
                        definition.get("comodel").cloned().unwrap_or(Value::Null),
                    );
                }
                property_fields.insert(id_field, entry.into());
            }
        }
    }
    Ok(property_fields)
}

method! {
    /// `_get_property_fields(fields, model, domain=())` (ir_exports.py:23):
    /// return property fields existing for the `domain`.
    async fn _get_property_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Object = p
            .opt("fields")?
            .ok_or_else(|| OdooError::internal("_get_property_fields() missing 1 required positional argument: 'fields'"))?;
        let model: String = p
            .opt("model")?
            .ok_or_else(|| OdooError::internal("_get_property_fields() missing 1 required positional argument: 'model'"))?;
        let domain: Option<Value> = p.opt("domain")?;
        p.done()?;
        let property_fields = _get_property_fields_impl(recs, &fields, &model, domain.as_ref()).await?;
        Ok(Ret::Value(property_fields.into()))
    }
}

/// The body of `_get_fields_info` (ir_exports.py:80); boxed so that the
/// recursion through `_graft_subfields` compiles.
fn _get_fields_info_impl<'a>(
    recs: &'a Records,
    model: &'a str,
    export_fields: Vec<String>,
) -> Pin<Box<dyn Future<Output = OdooResult<Vec<Object>>> + Send + 'a>> {
    Box::pin(async move {
        let model_recs = recs.env().model(model);
        let mut fields = model_recs
            .fields_get(
                None,
                Some(&[
                    "type".to_string(),
                    "string".to_string(),
                    "required".to_string(),
                    "relation_field".to_string(),
                    "default_export_compatible".to_string(),
                    "relation".to_string(),
                    "definition_record".to_string(),
                    "definition_record_field".to_string(),
                    "translate".to_string(),
                ]),
            )
            .await?;
        let property_fields = _get_property_fields_impl(recs, &fields, model, None).await?;
        for (key, value) in property_fields {
            fields.insert(key, value);
        }
        if export_fields.iter().any(|field| field == ".id") {
            let id_field = fields
                .get("id")
                .cloned()
                .unwrap_or_else(|| vals! {"string": "ID"}.into());
            fields.insert(".id".into(), id_field);
        }

        // To make fields retrieval more efficient, fetch all sub-fields of a
        // given field at the same time. Because the order in the export list
        // is arbitrary, this requires ordering all sub-fields of a given
        // field together so they can be fetched at the same time
        //
        // Works the following way:
        // * sort the list of fields to export, the default sorting order will
        //   put the field itself (if present, for xmlid) and all of its
        //   sub-fields right after it
        // * then, group on: the first field of the path (which is the same for
        //   a field and for its subfields and the length of splitting on the
        //   first '/', which basically means grouping the field on one side
        //   and all of the subfields on the other. This way, we have the field
        //   (for the xmlid) with length 1, and all of the subfields with the
        //   same base but a length "flag" of 2
        // * if we have a normal field (length 1), just add it to the info
        //   mapping (with its string) as-is
        // * otherwise, recursively call _get_fields_info via _graft_subfields.
        //   all _graft_subfields does is take the result of _get_fields_info
        //   (on the field's model) and prepend the current base (current
        //   field), which rebuilds the whole sub-tree for the field
        //
        // result: because we're not fetching the fields_get for half the
        // database models, fetching a namelist with a dozen fields (including
        // relational data) falls from ~6s to ~300ms (on the leads model).
        // export lists with no sub-fields (e.g. import_compatible lists with
        // no o2m) are even more efficient (from the same 6s to ~170ms, as
        // there's a single fields_get to execute)
        let mut sorted_fields = export_fields.clone();
        sorted_fields.sort();
        let mut field_info: Vec<Object> = Vec::new();
        // Python: itertools.groupby(sorted(export_fields), key=(base, length)) --
        // consecutive items with the same key.
        let mut index = 0;
        while index < sorted_fields.len() {
            let key = group_key(&sorted_fields[index]);
            let start = index;
            while index < sorted_fields.len() && group_key(&sorted_fields[index]) == key {
                index += 1;
            }
            let subfields = &sorted_fields[start..index];
            let (base, length) = key;
            if length == 2 {
                // subfields is a seq of $base/*rest, and not loaded yet
                let base_field = fields
                    .get(&base)
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {base:?}")))?;
                let relation = base_field
                    .get("relation")
                    .and_then(Value::as_str)
                    .ok_or_else(|| OdooError::internal(format!("field {base:?} has no 'relation'")))?
                    .to_string();
                let base_string = base_field
                    .get("string")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let rest: Vec<String> = subfields
                    .iter()
                    .map(|field| field.split_once('/').map(|(_, rest)| rest.to_string()).unwrap_or_default())
                    .collect();
                let grafted = _graft_subfields_impl(recs, &relation, &base, &base_string, rest).await?;
                field_info.extend(grafted);
            } else if let Some(field_dict) = fields.get(&base) {
                field_info.push(vals! {
                    "id": base,
                    "string": field_dict.get("string").cloned().unwrap_or(Value::Null),
                    "field_type": field_dict.get("type").cloned().unwrap_or(Value::Null),
                    "translate": field_dict.get("translate").map(Value::is_truthy).unwrap_or(false),
                });
            }
        }

        let mut indexes: HashMap<String, usize> = HashMap::new();
        for (i, fname) in export_fields.iter().enumerate() {
            indexes.entry(fname.clone()).or_insert(i);
        }
        field_info.sort_by_key(|field_dict| {
            let id = field_dict.get("id").and_then(Value::as_str).unwrap_or_default();
            indexes.get(id).copied().unwrap_or(usize::MAX)
        });
        Ok(field_info)
    })
}

/// The groupby key of `_get_fields_info` (ir_exports.py:126):
/// `(field.split('/', 1)[0], len(field.split('/', 1)))`.
fn group_key(field: &str) -> (String, usize) {
    match field.split_once('/') {
        Some((base, _rest)) => (base.to_string(), 2),
        None => (field.to_string(), 1),
    }
}

method! {
    /// `_get_fields_info(model, export_fields)` (ir_exports.py:80): resolve a
    /// list of technical export paths (e.g. ``partner_id/name``) into
    /// ``{'id', 'string', 'field_type', 'translate'}`` dicts whose
    /// ``string`` is the human readable label of the (possibly nested) field.
    async fn _get_fields_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p
            .opt("model")?
            .ok_or_else(|| OdooError::internal("_get_fields_info() missing 1 required positional argument: 'model'"))?;
        let export_fields: Vec<String> = p
            .opt("export_fields")?
            .ok_or_else(|| OdooError::internal("_get_fields_info() missing 1 required positional argument: 'export_fields'"))?;
        p.done()?;
        let field_info = _get_fields_info_impl(recs, &model, export_fields).await?;
        Ok(Ret::Value(Value::from_vec(
            field_info.into_iter().map(Value::Object).collect::<Vec<_>>(),
        )))
    }
}

/// The body of `_graft_subfields` (ir_exports.py:148): the fields info of
/// ``fields`` (rest paths) on ``model``, with ``prefix`` prepended to their
/// id and ``prefix_string`` to their string.
async fn _graft_subfields_impl(
    recs: &Records,
    model: &str,
    prefix: &str,
    prefix_string: &str,
    fields: Vec<String>,
) -> OdooResult<Vec<Object>> {
    let infos = _get_fields_info_impl(recs, model, fields).await?;
    Ok(infos
        .into_iter()
        .map(|mut field_info| {
            let id = field_info.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
            let string = field_info.get("string").and_then(Value::as_str).unwrap_or_default().to_string();
            field_info.insert("id".into(), v!(format!("{prefix}/{id}")));
            field_info.insert("string".into(), v!(format!("{prefix_string}/{string}")));
            field_info
        })
        .collect())
}

method! {
    /// `_graft_subfields(model, prefix, prefix_string, fields)`
    /// (ir_exports.py:148): a generator in Python; the port returns the list.
    async fn _graft_subfields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p
            .opt("model")?
            .ok_or_else(|| OdooError::internal("_graft_subfields() missing 1 required positional argument: 'model'"))?;
        let prefix: String = p
            .opt("prefix")?
            .ok_or_else(|| OdooError::internal("_graft_subfields() missing 1 required positional argument: 'prefix'"))?;
        let prefix_string: String = p
            .opt("prefix_string")?
            .ok_or_else(|| OdooError::internal("_graft_subfields() missing 1 required positional argument: 'prefix_string'"))?;
        let fields: Vec<String> = p
            .opt("fields")?
            .ok_or_else(|| OdooError::internal("_graft_subfields() missing 1 required positional argument: 'fields'"))?;
        p.done()?;
        let grafted = _graft_subfields_impl(recs, &model, &prefix, &prefix_string, fields).await?;
        Ok(Ret::Value(Value::from_vec(
            grafted.into_iter().map(Value::Object).collect::<Vec<_>>(),
        )))
    }
}

// ---------------------------------------------------------------------------
// IrExportsLine (ir_exports.py:160-167)
// ---------------------------------------------------------------------------

/// `ir.exports.line` (a `models.Model`): one field of a saved export.
pub struct IrExportsLine;

impl ModelDef for IrExportsLine {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.exports.line")
            .description("Exports Line")
            .order("sequence, id")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::integer("sequence").default(v!(10)),
            FieldDef::char("name").string("Field Name"),
            FieldDef::many2one("export_id", "ir.exports")
                .string("Export")
                .index(true)
                .ondelete("cascade"),
        ]
    }
}
