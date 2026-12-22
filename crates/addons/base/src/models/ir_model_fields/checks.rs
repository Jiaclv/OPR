//! Port of `odoo/addons/base/models/ir_model.py` lines 668-977: the computed,
//! onchange and constraint methods of `IrModelFields` (unit base-ir-model-fields).

use odoo::prelude::*;

use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use odoo_tools::safe_eval::expr_eval;

use super::ret_value;

// ---------------------------------------------------------------------------
// Computed fields (ir_model.py:668-740).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_relation_field_id()` (ir_model.py:669): the relation field of
    /// the one2many fields, as an `ir.model.fields` record.
    pub async fn _compute_relation_field_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for rec in recs.iter() {
            let state = rec.get("state").await?;
            let relation_field = rec.get("relation_field").await?;
            if state == v!("manual") && relation_field.is_truthy() {
                let relation = rec.get("relation").await?;
                let field = super::crud::get_impl(recs, &relation, &relation_field).await?;
                // `rec.relation_field_id = <recordset>`: the m2o holds the id
                let value = match field.ids() {
                    [id] => id.to_value(),
                    _ => null,
                };
                rec.set("relation_field_id", value).await?;
            } else {
                rec.set("relation_field_id", false).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_related_field_id()` (ir_model.py:677): the field the `related`
    /// chain ends on.
    pub async fn _compute_related_field_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for rec in recs.iter() {
            let state = rec.get("state").await?;
            let related = rec.get("related").await?;
            if state == v!("manual") && related.is_truthy() {
                let field = related_field_impl(&rec).await?;
                let value = match field.ids() {
                    [id] => id.to_value(),
                    _ => null,
                };
                rec.set("related_field_id", value).await?;
            } else {
                rec.set("related_field_id", false).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_selection()` (ir_model.py:685): the (deprecated) `selection`
    /// column, as the string form of the list of pairs.
    pub async fn _compute_selection(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for rec in recs.iter() {
            let ttype = rec.get("ttype").await?;
            if ttype == v!("selection") || ttype == v!("reference") {
                let field_id = rec.get("id").await?;
                let ret = recs
                    .model("ir.model.fields.selection")
                    .call("_get_selection", &[field_id], &Object::new())
                    .await?;
                let selection = ret_value(ret, "_get_selection")?;
                // Python: `rec.selection = str(...)` -- the repr of the list of pairs
                rec.set("selection", selection.to_string()).await?;
            } else {
                rec.set("selection", false).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_inverse_selection()` (ir_model.py:692): write the (deprecated)
    /// `selection` column back into the selection records.
    pub async fn _inverse_selection(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for rec in recs.iter() {
            let selection_value = rec.get("selection").await?;
            // Python: `literal_eval(rec.selection or "[]")`; the port evaluates
            // with the safe evaluator (expr_eval accepts literals too)
            let text = if selection_value.is_truthy() {
                selection_value.to_string()
            } else {
                "[]".to_string()
            };
            let selection = expr_eval(&text, None)?;
            let model = rec.get("model").await?;
            let name = rec.get("name").await?;
            recs.model("ir.model.fields.selection")
                .call("_update_selection", &[model, name, selection], &Object::new())
                .await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_copied()` (ir_model.py:698): whether the field is copied when
    /// duplicating a record.
    pub async fn _compute_copied(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for rec in recs.iter() {
            let ttype = rec.get("ttype").await?;
            let related = rec.get("related").await?;
            let compute = rec.get("compute").await?;
            let copied = ttype != v!("one2many") && !(related.is_truthy() || compute.is_truthy());
            rec.set("copied", copied).await?;
        }
        Ok(Ret::None)
    }
}

/// The body of `_get_allowed_index_types()`, callable on a singleton.
pub(crate) async fn get_allowed_index_types_impl(rec: &Records) -> OdooResult<Vec<Value>> {
    rec.ensure_one()?;
    let store = rec.get("store").await?;
    let ttype = rec.get("ttype").await?;
    if !store.is_truthy() || ttype == v!("one2many") || ttype == v!("many2many") {
        return Ok(Vec::new());
    }
    let translate = rec.get("translate").await?;
    let mut allowed = Vec::new();
    if !translate.is_truthy() {
        allowed.push(v!("btree"));
        allowed.push(v!("btree_not_null"));
    }
    let company_dependent = rec.get("company_dependent").await?;
    if (ttype == v!("char") || ttype == v!("text") || ttype == v!("html"))
        && !company_dependent.is_truthy()
        && rec.env().registry().has_trigram
    {
        allowed.push(v!("trigram"));
    }
    Ok(allowed)
}

odoo_orm::method! {
    /// `_get_allowed_index_types()` (ir_model.py:702): the index kinds this
    /// field may carry.
    pub async fn _get_allowed_index_types(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::from_vec(get_allowed_index_types_impl(recs).await?)))
    }
}

odoo_orm::method! {
    /// `_compute_allowed_index_types()` (ir_model.py:717).
    pub async fn _compute_allowed_index_types(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for field in recs.iter() {
            let allowed = get_allowed_index_types_impl(&field).await?;
            field.set("allowed_index_types", Value::from_vec(allowed)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_index()` (ir_model.py:722): drop the index when it is not
    /// allowed for the field.
    pub async fn _onchange_index(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for field in recs.iter() {
            let index = field.get("index").await?;
            if index.is_truthy() {
                let allowed = get_allowed_index_types_impl(&field).await?;
                if !allowed.iter().any(|allowed| allowed.py_eq(&index)) {
                    field.set("index", false).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_index()` (ir_model.py:728): a manual field's index must be
    /// supported by the field's type and storage.
    pub async fn _check_index(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for field in recs.iter() {
            let state = field.get("state").await?;
            let index = field.get("index").await?;
            if state != v!("manual") || !index.is_truthy() {
                continue;
            }
            let store = field.get("store").await?;
            let ttype = field.get("ttype").await?;
            if !store.is_truthy() || ttype == v!("one2many") || ttype == v!("many2many") {
                return Err(OdooError::validation(
                    "Only stored fields with a database column can be indexed.",
                ));
            }
            let translate = field.get("translate").await?;
            if translate.is_truthy() && index != v!("trigram") {
                return Err(OdooError::validation("Translated fields only support trigram indexes."));
            }
            if index == v!("trigram") {
                let company_dependent = field.get("company_dependent").await?;
                if (ttype != v!("char") && ttype != v!("text") && ttype != v!("html"))
                    || company_dependent.is_truthy()
                {
                    return Err(OdooError::validation(
                        "Trigram indexes are only supported on stored Char, Text, and HTML fields.",
                    ));
                }
                if !field.env().registry().has_trigram {
                    return Err(OdooError::validation(
                        "Trigram indexes require the PostgreSQL pg_trgm extension.",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Modules and name checks (ir_model.py:742-768).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_in_modules()` (ir_model.py:743): the installed modules the field is
    /// defined in.
    pub async fn _in_modules(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let installed = recs
            .model("ir.module.module")
            .search(&v!([v!(["state", "=", "installed"])]), 0, None, None)
            .await?;
        let mut installed_names = std::collections::BTreeSet::new();
        for name in installed.mapped("name").await? {
            installed_names.insert(name.to_string());
        }
        // Python: `models.Model._get_external_ids(self)` -- the base method
        let xml_ids = recs.get_external_ids().await?;
        for field in recs.iter() {
            let mut module_names = std::collections::BTreeSet::new();
            for (id, xmlids) in &xml_ids {
                if field.id()? == *id {
                    for xml_id in xmlids {
                        module_names.insert(xml_id.split('.').next().unwrap_or_default().to_string());
                    }
                }
            }
            let modules: Vec<String> = installed_names
                .intersection(&module_names)
                .cloned()
                .collect();
            field.set("modules", modules.join(", ")).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_domain()` (ir_model.py:752): the domain must be a valid
    /// Python expression.
    pub async fn _check_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for field in recs.iter() {
            let domain = field.get("domain").await?;
            let text = if domain.is_truthy() { domain.to_string() } else { "[]".to_string() };
            if let Err(e) = expr_eval(&text, None) {
                return Err(OdooError::validation(format!(
                    "An error occurred while evaluating the domain:\n{e}"
                )));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_name()` (ir_model.py:762): the field name must be a valid
    /// PostgreSQL identifier.
    pub async fn _check_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for field in recs.iter() {
            let name = field.get("name").await?.to_string();
            if let Err(e) = odoo_orm::utils::check_pg_name(&name) {
                // Python catches ValidationError only and replaces the message
                if e.is_user_error() {
                    return Err(OdooError::validation(
                        "Field names can only contain characters, digits and underscores (up to 63).",
                    ));
                }
                return Err(e);
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Related fields (ir_model.py:777-846).
// ---------------------------------------------------------------------------

/// The body of `_related_field()`: the `ir.model.fields` record the `related`
/// chain of ``rec`` ends on.
pub(crate) async fn related_field_impl(rec: &Records) -> OdooResult<Records> {
    let related = rec.get("related").await?.to_string();
    let names: Vec<&str> = related.split('.').collect();
    let last = names.len() - 1;
    let mut model_name = {
        let model = rec.get("model").await?;
        if model.is_truthy() {
            model.to_string()
        } else {
            let model_id = rec.recs("model_id").await?;
            model_id.get("model").await?.to_string()
        }
    };
    let mut field = rec.browse(());
    for (index, name) in names.iter().enumerate() {
        let name_value = Value::from(*name);
        field = super::crud::get_impl(rec, &Value::from(model_name.as_str()), &name_value).await?;
        if field.is_empty() {
            return Err(OdooError::user(format!(
                "Unknown field name \"{name}\" in related field \"{related}\""
            )));
        }
        let relation = field.get("relation").await?;
        if index < last && !relation.is_truthy() {
            return Err(OdooError::user(format!(
                "Non-relational field name \"{name}\" in related field \"{related}\""
            )));
        }
        let registry = rec.env().registry();
        if index < last && registry.ready {
            let store = field.get("store").await?;
            let searchable = store.is_truthy()
                || registry
                    .get_model(&model_name)
                    .ok()
                    .and_then(|class| class.field(name).map(field_searchable))
                    .unwrap_or(false);
            if !searchable {
                return Err(OdooError::user(format!(
                    "Field \"{name}\" in related path \"{related}\" is not searchable. \
                     Non-searchable fields cannot be used in related fields."
                )));
            }
        }
        model_name = relation.to_string();
    }
    Ok(field)
}

/// Python `field._description_searchable` (orm/fields.py:1030): whether the
/// field can be searched (`compute_sql` is not carried by the port's fields).
fn field_searchable(field: &FieldDef) -> bool {
    field.store == Some(true) || field.search.is_some()
}

odoo_orm::method! {
    /// `_related_field()` (ir_model.py:777).
    pub async fn _related_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(related_field_impl(recs).await?.into())
    }
}

odoo_orm::method! {
    /// `_check_related()` (ir_model.py:813): a manual related field must have
    /// the same type and comodel as the field it points to.
    pub async fn _check_related(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for rec in recs.iter() {
            let state = rec.get("state").await?;
            let related = rec.get("related").await?;
            if state == v!("manual") && related.is_truthy() {
                let field = related_field_impl(&rec).await?;
                let field_ttype = field.get("ttype").await?;
                let ttype = rec.get("ttype").await?;
                let related_str = related.to_string();
                if field_ttype != ttype {
                    return Err(OdooError::validation(format!(
                        "Related field \"{related_str}\" does not have type \"{}\"",
                        ttype.to_string()
                    )));
                }
                let field_relation = field.get("relation").await?;
                let relation = rec.get("relation").await?;
                if !field_relation.py_eq(&relation) {
                    return Err(OdooError::validation(format!(
                        "Related field \"{related_str}\" does not have comodel \"{}\"",
                        relation.to_string()
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_related()` (ir_model.py:831): fill the type and comodel from
    /// the related field.
    pub async fn _onchange_related(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let related = recs.get("related").await?;
        if related.is_truthy() {
            // Python catches UserError only; other errors propagate
            let field = match related_field_impl(recs).await {
                Ok(field) => field,
                Err(e) if e.is_user_error() => {
                    return Ok(v!({"warning": v!({
                        "title": "Warning",
                        "message": e.to_string(),
                    })})
                    .into());
                }
                Err(e) => return Err(e),
            };
            recs.set("ttype", field.get("ttype").await?).await?;
            recs.set("relation", field.get("relation").await?).await?;
            recs.set("readonly", true).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_relation()` (ir_model.py:842): warn when the comodel does
    /// not exist.
    pub async fn _onchange_relation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let relation = recs.get("relation").await?.to_string();
        // Python: `self._check_relation()` on the singleton, catching
        // ValidationError only
        match check_relation_impl(recs).await {
            Ok(()) => Ok(Ret::None),
            Err(e) if e.is_user_error() => Ok(v!({"warning": v!({
                "title": format!("Model {relation} does not exist"),
                "message": e.to_string(),
            })})
            .into()),
            Err(e) => Err(e),
        }
    }
}

/// The body of `_check_relation()`.
async fn check_relation_impl(recs: &Records) -> OdooResult<()> {
    for rec in recs.iter() {
        let state = rec.get("state").await?;
        let relation = rec.get("relation").await?;
        if state == v!("manual") && relation.is_truthy() {
            let ret = recs.model("ir.model").call("_get_id", &[relation.clone()], &Object::new()).await?;
            let model_id = ret_value(ret, "_get_id")?;
            if !model_id.is_truthy() {
                return Err(OdooError::validation(format!(
                    "Unknown model name '{}' in Related Model",
                    relation.to_string()
                )));
            }
        }
    }
    Ok(())
}

odoo_orm::method! {
    /// `_check_relation()` (ir_model.py:849).
    pub async fn _check_relation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        check_relation_impl(recs).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_depends()` (ir_model.py:855): check whether all fields in
    /// dependencies are valid.
    pub async fn _check_depends(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let depends = record.get("depends").await?;
            if !depends.is_truthy() {
                continue;
            }
            let depends_str = depends.to_string();
            let model_name = record.get("model").await?.to_string();
            let mut model = recs.env().model(&model_name);
            for seq in depends_str.split(',') {
                let seq = seq.trim();
                if seq.is_empty() {
                    return Err(OdooError::user(format!(
                        "Empty dependency in \"{}\"",
                        depends_str
                    )));
                }
                let names: Vec<&str> = seq.trim().split('.').collect();
                let last = names.len() - 1;
                for (index, name) in names.iter().enumerate() {
                    if *name == "id" {
                        return Err(OdooError::user("Compute method cannot depend on field 'id'"));
                    }
                    let field = model
                        .class()
                        .field(name)
                        .ok_or_else(|| {
                            OdooError::user(format!(
                                "Unknown field \"{}\" in dependency \"{}\"",
                                name,
                                seq.trim()
                            ))
                        })?
                        .clone();
                    if index < last && !field.ty.is_relational() {
                        return Err(OdooError::user(format!(
                            "Non-relational field \"{}\" in dependency \"{}\"",
                            name,
                            seq.trim()
                        )));
                    }
                    if index < last {
                        model = model.recs(name).await?;
                    }
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_compute()` (ir_model.py:885): a field with compute code is
    /// readonly.
    pub async fn _onchange_compute(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let compute = recs.get("compute").await?;
        if compute.is_truthy() {
            recs.set("readonly", true).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_relation_table()` (ir_model.py:890).
    pub async fn _check_relation_table(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for rec in recs.iter() {
            let relation_table = rec.get("relation_table").await?;
            if relation_table.is_truthy() {
                odoo_orm::utils::check_pg_name(&relation_table.to_string())?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_relation_field()` (ir_model.py:896): the inverse field of a
    /// manual one2many must exist on the comodel.
    pub async fn _check_relation_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python keeps the last checked record in `rec` for the error message
        let mut bad: Option<(Value, Value)> = None;
        for record in recs.iter() {
            let state = record.get("state").await?;
            let ttype = record.get("ttype").await?;
            let relation_field = record.get("relation_field").await?;
            if state == v!("manual") && ttype == v!("one2many") && relation_field.is_truthy() {
                let relation = record.get("relation").await?;
                let field = super::crud::get_impl(recs, &relation, &relation_field).await?;
                if field.is_empty() && bad.is_none() {
                    // Python's `any()` stops at the first failing record, and
                    // the error message uses the walrus-bound `rec`
                    bad = Some((relation_field, relation));
                }
            }
        }
        if let Some((relation_field, relation)) = bad {
            return Err(OdooError::validation(format!(
                "Unknown field \"{}\" on model \"{}\" in Relation Field",
                relation_field.to_string(),
                relation.to_string()
            )));
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_currency_field()` (ir_model.py:911): a manual monetary field
    /// must point to a many2one to res.currency.
    pub async fn _check_currency_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for rec in recs.iter() {
            let state = rec.get("state").await?;
            let ttype = rec.get("ttype").await?;
            if state == v!("manual") && ttype == v!("monetary") {
                let currency_field = rec.get("currency_field").await?;
                let currency_field_record = if !currency_field.is_truthy() {
                    let model = rec.get("model").await?;
                    let field =
                        super::crud::get_impl(recs, &model, &v!("currency_id")).await?;
                    if field.is_empty() {
                        super::crud::get_impl(recs, &model, &v!("x_currency_id")).await?
                    } else {
                        field
                    }
                    // Python: `currency_field = ... or ...` -- empty recordsets
                    // are falsy, so the fallback wins only when the first is empty
                } else {
                    let model = rec.get("model").await?;
                    let field = super::crud::get_impl(recs, &model, &currency_field).await?;
                    if field.is_empty() {
                        return Err(OdooError::validation(format!(
                            "Unknown field specified \"{}\" in currency_field",
                            currency_field.to_string()
                        )));
                    }
                    field
                };
                if currency_field_record.is_empty() {
                    return Err(OdooError::validation(
                        "Currency field is empty and there is no fallback field in the model",
                    ));
                }
                let field_ttype = currency_field_record.get("ttype").await?;
                if field_ttype != v!("many2one") {
                    return Err(OdooError::validation("Currency field does not have type many2one"));
                }
                let field_relation = currency_field_record.get("relation").await?;
                if field_relation != v!("res.currency") {
                    return Err(OdooError::validation(
                        "Currency field should have a res.currency relation",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Custom many2many names (ir_model.py:928-977).
// ---------------------------------------------------------------------------

/// The body of `_custom_many2many_names()`: the default table and columns of a
/// custom many2many field.
pub(crate) async fn custom_many2many_names_impl(
    recs: &Records,
    model_name: &str,
    comodel_name: &str,
) -> OdooResult<(String, String, String)> {
    let rel1 = recs.env().try_model(model_name)?.class().table();
    let rel2 = recs.env().try_model(comodel_name)?.class().table();
    let table = match rel1.as_str() < rel2.as_str() {
        true => format!("x_{rel1}_{rel2}_rel"),
        false => format!("x_{rel2}_{rel1}_rel"),
    };
    if rel1 == rel2 {
        Ok((table, "id1".to_string(), "id2".to_string()))
    } else {
        Ok((table, format!("{rel1}_id"), format!("{rel2}_id")))
    }
}

odoo_orm::method! {
    /// `_custom_many2many_names(model_name, comodel_name)` (ir_model.py:929):
    /// return default names for the table and columns of a custom many2many
    /// field.
    pub async fn _custom_many2many_names(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let comodel_name: String = p.get("comodel_name", String::new())?;
        p.done()?;
        let (table, column1, column2) = custom_many2many_names_impl(recs, &model_name, &comodel_name).await?;
        Ok(Value::Tuple(vec![
            Value::from(table),
            Value::from(column1),
            Value::from(column2),
        ])
        .into())
    }
}

odoo_orm::method! {
    /// `_onchange_ttype()` (ir_model.py:940): fill (or clear) the custom
    /// many2many table and columns.
    pub async fn _onchange_ttype(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ttype = recs.get("ttype").await?;
        let model_id = recs.get("model_id").await?;
        let relation = recs.get("relation").await?;
        if ttype == v!("many2many") && model_id.is_truthy() && relation.is_truthy() {
            if !recs.env().contains_model(&relation.to_string()) {
                return Ok(Ret::None);
            }
            let model = recs.recs("model_id").await?;
            let model_name = model.get("model").await?.to_string();
            let (relation_table, column1, column2) =
                custom_many2many_names_impl(recs, &model_name, &relation.to_string()).await?;
            recs.set("relation_table", relation_table).await?;
            recs.set("column1", column1).await?;
            recs.set("column2", column2).await?;
        } else {
            recs.set("relation_table", false).await?;
            recs.set("column1", false).await?;
            recs.set("column2", false).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_relation_table()` (ir_model.py:952): check whether other
    /// fields use the same table.
    pub async fn _onchange_relation_table(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let relation_table = recs.get("relation_table").await?;
        if relation_table.is_truthy() {
            let ids = Value::Tuple(recs.ids().iter().map(Id::to_value).collect());
            let domain = v!([
                v!(["ttype", "=", "many2many"]),
                v!(["relation_table", "=", relation_table.clone()]),
                v!(["id", "not in", ids]),
            ]);
            let others = recs.search(&domain, 0, None, None).await?;
            if !others.is_empty() {
                let relation = recs.get("relation").await?;
                let model = recs.get("model").await?;
                for other in others.iter() {
                    let other_model = other.get("model").await?;
                    let other_relation = other.get("relation").await?;
                    if other_model.py_eq(&relation) && other_relation.py_eq(&model) {
                        // other is a candidate inverse field
                        recs.set("column1", other.get("column2").await?).await?;
                        recs.set("column2", other.get("column1").await?).await?;
                        return Ok(Ret::None);
                    }
                }
                return Ok(v!({"warning": v!({
                    "title": "Warning",
                    "message": format!(
                        "The table \"{}\" is used by another, possibly incompatible field(s).",
                        relation_table.to_string()
                    ),
                })})
                .into());
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_on_delete_required_m2o()` (ir_model.py:971): a required many2one
    /// cannot delete its target by setting null.
    pub async fn _check_on_delete_required_m2o(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for rec in recs.iter() {
            let ttype = rec.get("ttype").await?;
            let required = rec.get("required").await?;
            let on_delete = rec.get("on_delete").await?;
            if ttype == v!("many2one") && required.is_truthy() && on_delete == v!("set null") {
                let name = rec.get("name").await?.to_string();
                return Err(OdooError::validation(format!(
                    "The m2o field {name} is required but declares its ondelete policy \
                     as being 'set null'. Only 'restrict' and 'cascade' make sense."
                )));
            }
        }
        Ok(Ret::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;
    use std::sync::Arc;

    /// The unit crate carries no async runtime; the futures under test never
    /// yield (they touch no I/O), so poll them to completion directly.
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        let mut fut = std::pin::pin!(fut);
        loop {
            match fut.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(output) => return output,
                std::task::Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    /// A registry with the models `_custom_many2many_names` looks up (no
    /// database involved).
    fn test_env() -> (Environment, Arc<ModelClass>) {
        let mut registry = Registry::init("base_ir_model_fields_checks_test", Vec::new());
        let class = Arc::new(ModelClass::new("ir.model.fields", ModelMeta::new("ir.model.fields")));
        registry.set_model("ir.model.fields", Arc::clone(&class));
        registry.set_model("res.partner", Arc::new(ModelClass::new("res.partner", ModelMeta::new("res.partner"))));
        registry.set_model("res.users", Arc::new(ModelClass::new("res.users", ModelMeta::new("res.users"))));
        (Environment::detached(Arc::new(registry)), class)
    }

    #[test]
    fn test_custom_many2many_names() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, ());
        // Python: `'x_%s_%s_rel' % tuple(sorted([rel1, rel2]))`
        let (table, column1, column2) =
            block_on(custom_many2many_names_impl(&recs, "res.partner", "res.users")).unwrap();
        assert_eq!(table, "x_res_partner_res_users_rel");
        assert_eq!(column1, "res_partner_id");
        assert_eq!(column2, "res_users_id");
        // the same model on both sides: id1 / id2
        let (table, column1, column2) =
            block_on(custom_many2many_names_impl(&recs, "res.partner", "res.partner")).unwrap();
        assert_eq!(table, "x_res_partner_res_partner_rel");
        assert_eq!(column1, "id1");
        assert_eq!(column2, "id2");
        // the pair order does not matter (the names are sorted)
        let (table, _, _) = block_on(custom_many2many_names_impl(&recs, "res.users", "res.partner")).unwrap();
        assert_eq!(table, "x_res_partner_res_users_rel");
    }

    #[test]
    fn test_field_searchable() {
        // Python `field._description_searchable = bool(store or search or compute_sql)`
        let plain = defined("res.partner", FieldDef::char("ref"));
        assert!(field_searchable(&plain)); // plain fields are stored
        let unstored = defined("res.partner", FieldDef::char("ref").store(false));
        assert!(!field_searchable(&unstored));
        let searched = defined("res.partner", FieldDef::char("ref").store(false).search("_search_ref"));
        assert!(field_searchable(&searched));
    }

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }
}
