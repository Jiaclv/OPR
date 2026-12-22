//! Port of `odoo/addons/account/models/product_catalog_line_mixin.py` (46
//! lines) and `product_catalog_mixin.py` (303 lines) (unit
//! account-mdl-product): the account extensions of the two catalog mixins of
//! the product addon. Both are pure `_inherit` extensions of abstract models:
//! they register the methods only, the defining classes belong to the product
//! addon.
//!
//! The recordset arguments that cross models (`parent_record` of
//! `_consider_in_catalog` / `_get_product_catalog_lines_data`) travel as a
//! `[model_name, ids]` reference browsed in the current environment (the
//! dynamic-call convention of the port) — see the status file.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldArgs, FieldDef};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::models_recordset::BoxedPredicate;
use odoo_orm::records::Records;

use super::{call_bool, call_object, call_value, command, db_id, id_value, ids_of_value, into_value, rec_ids_value, recs_of_value, value_eq};

// ---------------------------------------------------------------------------
// Shared helpers of the mixin methods
// ---------------------------------------------------------------------------

/// The recordset a `[model_name, ids]` reference stands for (a record of an
/// unknown model crossing a dynamic call), browsed in the current
/// environment.
fn referenced_recs(value: &Value, recs: &Records) -> OdooResult<Records> {
    if let Some(items) = value.as_slice() {
        if items.len() == 2 {
            if let Some(model_name) = items[0].as_str() {
                return Ok(recs.env().model(model_name).browse(ids_of_value(&items[1])));
            }
        }
    }
    Err(OdooError::internal(
        "expected a [model_name, ids] record reference for the catalog parent record",
    ))
}

/// The `Object` a dynamic-call result carries (`Ret::None` reads as an empty
/// dict).
fn into_object(ret: Ret) -> OdooResult<Object> {
    match ret {
        Ret::Value(value) => Ok(value.as_object().cloned().unwrap_or_default()),
        Ret::None => Ok(Object::new()),
        Ret::Records(_) => Err(OdooError::internal("the dynamic call did not return a dict")),
    }
}

/// `sum(recordset.mapped(field))`.
async fn sum_mapped(recs: &Records, field: &str) -> OdooResult<f64> {
    let mut total = 0.0;
    for value in recs.mapped(field).await? {
        total += value
            .to_f64()
            .ok_or_else(|| OdooError::internal(format!("sum: the {field} values are not numbers")))?;
    }
    Ok(total)
}

/// The comodel of the child field (`self._fields[child_field].comodel_name`).
fn comodel_of(recs: &Records, child_field: &str) -> OdooResult<String> {
    let field = recs.class().get_field(child_field)?;
    field
        .comodel()
        .map(str::to_string)
        .ok_or_else(|| OdooError::internal(format!("the field {child_field} has no comodel")))
}

/// The inverse field of the child field
/// (`self._fields[child_field].inverse_name`).
fn inverse_name_of(recs: &Records, child_field: &str) -> OdooResult<String> {
    let field = recs.class().get_field(child_field)?;
    match &field.args {
        FieldArgs::One2many { inverse_name, .. } => inverse_name
            .clone()
            .ok_or_else(|| OdooError::internal(format!("the field {child_field} has no inverse_name"))),
        _ => Err(OdooError::internal(format!("the field {child_field} is not a one2many"))),
    }
}

/// `self.with_company(self.company_id)` — the rebinding every catalog method
/// does (`# noqa: PLW0642` in the Python source).
async fn with_own_company<'a>(recs: &'a Records) -> OdooResult<Records> {
    let company = recs.recs("company_id").await?;
    recs.with_company(&company).await
}

// ---------------------------------------------------------------------------
// `ProductCatalogLineMixin` (product_catalog_line_mixin.py)
// ---------------------------------------------------------------------------

/// `class ProductCatalogLineMixin(models.AbstractModel)`
/// (product_catalog_line_mixin.py:6): the account extension of the catalog
/// line mixin.
pub struct ProductCatalogLineMixin;

impl ModelDef for ProductCatalogLineMixin {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension of the abstract mixin of the product addon
        ModelMeta::extending(&["product.catalog.line.mixin"]).abstract_()
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_consider_in_catalog", consider_in_catalog),
            Method::new("_is_in_section", is_in_section),
            Method::new("_get_product_catalog_lines_data", get_product_catalog_lines_data),
            // TODO VFE make (sub)section mixin
            Method::new("_is_line_in_section", is_line_in_section),
        ]
    }
}

odoo_orm::method! {
    /// `_consider_in_catalog(self, parent_record, *, section_id=None,
    /// **kwargs)` (product_catalog_line_mixin.py:9): only consider the lines
    /// in the current section (if any).
    pub async fn consider_in_catalog(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let parent_record: Value = p.get("parent_record", Value::Null)?;
        let section_id: Option<Value> = p.opt("section_id")?;
        let (extra_args, extra_kwargs) = p.remaining();
        if !extra_args.is_empty() {
            return Err(OdooError::internal(format!(
                "got unexpected positional argument(s): {}",
                extra_args.iter().map(Value::py_repr).collect::<Vec<_>>().join(", ")
            )));
        }
        // return super()._consider_in_catalog(parent_record, **kwargs) and (
        //     not parent_record._has_sections() or self._is_in_section(section_id))
        let parent = referenced_recs(&parent_record, recs)?;
        let has_sections = call_bool(&parent, "_has_sections", &[], &Object::new()).await?;
        let in_section = if !has_sections {
            true
        } else {
            call_bool(
                recs,
                "_is_in_section",
                &[section_id.unwrap_or(Value::Null)],
                &Object::new(),
            )
            .await?
        };
        let super_result = cx.call_super(recs, &[parent_record], &extra_kwargs).await?;
        let considered = into_value(super_result).is_truthy() && in_section;
        Ok(Ret::Value(Value::from(considered)))
    }
}

odoo_orm::method! {
    /// `_is_in_section(self, section_id=None)` (product_catalog_line_mixin.py:15):
    /// check if line belongs to given section or subsection in catalog.
    pub async fn is_in_section(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let section_id: Option<Value> = p.opt("section_id")?;
        p.done()?;
        recs.ensure_one()?;
        let section_id = section_id
            .filter(|v| v.is_truthy())
            .or_else(|| recs.env().context().get("section_id").cloned());
        if !section_id.as_ref().map(Value::is_truthy).unwrap_or(false) {
            // Line should not belong to any section.
            let parent = recs.recs("parent_id").await?;
            return Ok(Ret::Value(Value::from(parent.is_empty())));
        }
        // return self.browse(section_id)._is_line_in_section(self)
        let section = recs.browse(ids_of_value(section_id.as_ref().unwrap()));
        let ret = section.call("_is_line_in_section", &[rec_ids_value(recs)?], &Object::new()).await?;
        Ok(Ret::Value(Value::from(into_value(ret).is_truthy())))
    }
}

odoo_orm::method! {
    /// `_get_product_catalog_lines_data(self, parent_record, **kwargs)`
    /// (product_catalog_line_mixin.py:26): override of `product` to add the
    /// subtotal.
    pub async fn get_product_catalog_lines_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let parent_record: Value = p.get("parent_record", Value::Null)?;
        let extra_kwargs = p.remaining().1;
        // vals = super()._get_product_catalog_lines_data(parent_record, **kwargs)
        let mut vals = into_object(cx.call_super(recs, &[parent_record.clone()], &extra_kwargs).await?)?;
        let parent = referenced_recs(&parent_record, recs)?;
        let show_prices = call_bool(&parent, "_has_sections", &[], &Object::new()).await?
            && call_bool(&parent, "_show_prices", &[], &Object::new()).await?;
        if show_prices {
            vals.insert("subtotal".to_string(), Value::from(sum_mapped(recs, "price_subtotal").await?));
        }
        Ok(Ret::Value(Value::Object(vals)))
    }
}

odoo_orm::method! {
    /// `_is_line_in_section(self, line)` (product_catalog_line_mixin.py:36):
    /// return whether the line is a direct or indirect child of the section.
    pub async fn is_line_in_section(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let line: Value = p.get("line", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let line = recs_of_value(&line, recs);
        // is_direct_child = line.parent_id == self
        let line_parent = line.recs("parent_id").await?;
        let is_direct_child = line_parent == *recs;
        // is_indirect_child = (
        //     self.display_type == "line_section"
        //     and line.parent_id
        //     and line.parent_id.display_type == "line_subsection"
        //     and line.parent_id.parent_id == self
        // )
        let mut is_indirect_child = false;
        if value_eq(&recs.get("display_type").await?, &v!("line_section")) && !line_parent.is_empty() {
            let parent_display_type = line_parent.get("display_type").await?;
            if value_eq(&parent_display_type, &v!("line_subsection")) {
                let parent_parent = line_parent.recs("parent_id").await?;
                is_indirect_child = parent_parent == *recs;
            }
        }
        Ok(Ret::Value(Value::from(is_direct_child || is_indirect_child)))
    }
}

// ---------------------------------------------------------------------------
// `ProductCatalogMixin` (product_catalog_mixin.py)
// ---------------------------------------------------------------------------

/// `class ProductCatalogMixin(models.AbstractModel)`
/// (product_catalog_mixin.py:8): the account extension of the catalog mixin.
pub struct ProductCatalogMixin;

impl ModelDef for ProductCatalogMixin {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["product.catalog.mixin"]).abstract_()
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_has_sections", has_sections),
            Method::new(
                "_get_action_add_from_catalog_extra_context",
                get_action_add_from_catalog_extra_context,
            ),
            Method::new("_get_product_catalog_record_lines", get_product_catalog_record_lines),
            Method::new("_get_updated_order_line_info", get_updated_order_line_info),
            Method::new("_catalog_prepare_new_line_vals", catalog_prepare_new_line_vals),
            Method::new("get_catalog_section_data", get_catalog_section_data),
            Method::new("_get_sections", get_sections),
            Method::new("create_section", create_section),
            Method::new("_prepare_lines_insertion", prepare_lines_insertion),
            Method::new("delete_section", delete_section),
            Method::new("duplicate_section", duplicate_section),
            Method::new("rename_section", rename_section),
            Method::new("resequence_sections", resequence_sections),
        ]
    }
}

odoo_orm::method! {
    /// `_has_sections(self)` (product_catalog_mixin.py:11): determine whether
    /// this model handles (sub)sections. Must be overridden to enable
    /// (sub)sections update in the catalog.
    pub async fn has_sections(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

odoo_orm::method! {
    /// `_get_action_add_from_catalog_extra_context(self)`
    /// (product_catalog_mixin.py:18).
    pub async fn get_action_add_from_catalog_extra_context(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // res = super()._get_action_add_from_catalog_extra_context()
        let mut res = into_object(cx.call_super(recs, args, kwargs).await?)?;
        if call_bool(recs, "_has_sections", &[], &Object::new()).await? {
            // res['show_sections'] = bool(self.id) — `bool(NewId)` follows the
            // origin of the record under construction
            let show_sections = match recs.ids().first() {
                Some(Id::Db(id)) => *id != 0,
                Some(Id::New(new_id)) => new_id.origin().is_some(),
                None => false,
            };
            res.insert("show_sections".to_string(), Value::from(show_sections));
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

odoo_orm::method! {
    /// `_get_product_catalog_record_lines(self, product_ids, child_field, *,
    /// section_id=None, **kwargs)` (product_catalog_mixin.py:26).
    pub async fn get_product_catalog_record_lines(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_ids: Value = p.get("product_ids", Value::Null)?;
        let child_field: String = p.get("child_field", String::new())?;
        let section_id: Option<Value> = p.opt("section_id")?;
        let extra_kwargs = p.remaining().1;
        let has_sections = call_bool(recs, "_has_sections", &[], &Object::new()).await?;
        if !has_sections || section_id.is_some() {
            let mut super_kwargs = extra_kwargs;
            super_kwargs.insert("section_id".to_string(), section_id.unwrap_or(Value::Null));
            return cx.call_super(recs, &[product_ids, Value::from(child_field)], &super_kwargs).await;
        }
        // If no particular section was chosen, use the first one by
        // default (if any).
        let lines = recs.recs(&child_field).await?;
        let mut first_child: Option<Records> = None;
        for line in lines.iter() {
            if value_eq(&line.get("display_type").await?, &v!("line_section")) {
                first_child = Some(line);
                break;
            }
        }
        let mut section_id = section_id;
        if let Some(first_child) = first_child {
            section_id = Some(id_value(&first_child)?);
        }
        let mut super_kwargs = extra_kwargs;
        super_kwargs.insert("section_id".to_string(), section_id.unwrap_or(Value::Null));
        cx.call_super(recs, &[product_ids, Value::from(child_field)], &super_kwargs).await
    }
}

odoo_orm::method! {
    /// `_get_updated_order_line_info(self, catalog_line, product, uom,
    /// **kwargs)` (product_catalog_mixin.py:46).
    pub async fn get_updated_order_line_info(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let catalog_line: Value = p.get("catalog_line", Value::Null)?;
        let product: Value = p.get("product", Value::Null)?;
        let uom: Value = p.get("uom", Value::Null)?;
        let extra_kwargs = p.remaining().1;
        let mut vals = into_object(cx.call_super(recs, &[catalog_line.clone(), product, uom], &extra_kwargs).await?)?;
        if call_bool(recs, "_has_sections", &[], &Object::new()).await?
            && call_bool(recs, "_show_prices", &[], &Object::new()).await?
        {
            // vals["subtotal"] = sum(catalog_line.mapped("price_subtotal"))
            //     if catalog_line else 0
            let subtotal = if catalog_line.is_truthy() {
                let line = recs_of_value(&catalog_line, recs);
                sum_mapped(&line, "price_subtotal").await?
            } else {
                0.0
            };
            vals.insert("subtotal".to_string(), Value::from(subtotal));
        }
        Ok(Ret::Value(Value::Object(vals)))
    }
}

odoo_orm::method! {
    /// `_catalog_prepare_new_line_vals(self, child_field, *args,
    /// section_id=None, **kwargs)` (product_catalog_mixin.py:52).
    pub async fn catalog_prepare_new_line_vals(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let child_field: String = p.get("child_field", String::new())?;
        let section_id: Option<Value> = p.opt("section_id")?;
        let (extra_args, extra_kwargs) = p.remaining();
        // vals = super()._catalog_prepare_new_line_vals(child_field, *args,
        //     section_id=section_id, **kwargs)
        let mut super_args = vec![Value::from(child_field.clone())];
        super_args.extend(extra_args);
        let mut super_kwargs = extra_kwargs;
        super_kwargs.insert("section_id".to_string(), section_id.clone().unwrap_or(Value::Null));
        let mut vals = into_object(cx.call_super(recs, &super_args, &super_kwargs).await?)?;
        if call_bool(recs, "_has_sections", &[], &Object::new()).await? {
            // Insert on last position of (sub)section
            let sequence = call_value(
                recs,
                "_prepare_lines_insertion",
                &[Value::from(child_field.clone())],
                &vals! {"into_section_id": section_id.unwrap_or(Value::Null)},
            )
            .await?;
            vals.insert("sequence".to_string(), sequence);
        }
        Ok(Ret::Value(Value::Object(vals)))
    }
}

odoo_orm::method! {
    /// `get_catalog_section_data(self, child_field, **kwargs)`
    /// (product_catalog_mixin.py:65): return order information and sections
    /// for the product catalog.
    ///
    /// :param str child_field: Field name of the order's lines (e.g., 'order_line').
    /// :return: A dictionary containing order information and sections data.
    pub async fn get_catalog_section_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let child_field: String = p.get("child_field", String::new())?;
        let (extra_args, _extra_kwargs) = p.remaining();
        if !extra_args.is_empty() {
            return Err(OdooError::internal(format!(
                "got unexpected positional argument(s): {}",
                extra_args.iter().map(Value::py_repr).collect::<Vec<_>>().join(", ")
            )));
        }
        recs.ensure_one()?;
        let recs = with_own_company(recs).await?;
        let mut data = Object::new();
        data.insert("name".to_string(), recs.get("display_name").await?);
        let sections = call_value(&recs, "_get_sections", &[Value::from(child_field.clone())], &Object::new()).await?;
        data.insert("sections".to_string(), sections);
        if call_bool(&recs, "_show_prices", &[], &Object::new()).await? {
            data.insert("amountUntaxed".to_string(), recs.get("amount_untaxed").await?);
        }
        Ok(Ret::Value(Value::Object(data)))
    }
}

odoo_orm::method! {
    /// `_get_sections(self, child_field)` (product_catalog_mixin.py:83):
    /// return section data for the product catalog display.
    ///
    /// :param str child_field: name of the one2many field holding the catalog
    ///                         lines.
    /// :return: Ordered list of section details (id, name, parent_id,
    ///          subtotal)
    pub async fn get_sections(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let child_field: String = p.get("child_field", String::new())?;
        p.done()?;
        let lines = recs.recs(&child_field).await?.sorted(Some("sequence"), false).await?;
        let show_prices = call_bool(recs, "_show_prices", &[], &Object::new()).await?;
        let mut section_details: Vec<Value> = Vec::new();
        for line in lines.iter() {
            let display_type = line.get("display_type").await?;
            let is_section = value_eq(&display_type, &v!("line_section"))
                || value_eq(&display_type, &v!("line_subsection"));
            if !is_section {
                continue;
            }
            let mut detail = Object::new();
            detail.insert("id".to_string(), id_value(&line)?);
            detail.insert("name".to_string(), line.get("name").await?);
            detail.insert("parent_id".to_string(), id_value(&line.recs("parent_id").await?)?);
            if show_prices {
                let section_lines = recs_of_value(
                    &call_value(&line, "_get_section_lines", &[], &Object::new()).await?,
                    &line,
                );
                detail.insert(
                    "subtotal".to_string(),
                    Value::from(sum_mapped(&section_lines, "price_subtotal").await?),
                );
            }
            section_details.push(Value::Object(detail));
        }
        // no_section_lines = lines.filtered(lambda line:
        //     line.display_type not in ('line_section', 'line_subsection')
        //     and not line.parent_id)
        let no_section_lines = lines
            .filtered(|line| {
                Box::pin(async move {
                    let display_type = line.get("display_type").await?;
                    let is_section = value_eq(&display_type, &v!("line_section"))
                        || value_eq(&display_type, &v!("line_subsection"));
                    let parent = line.recs("parent_id").await?;
                    Ok(!is_section && parent.is_empty())
                }) as BoxedPredicate<'_>
            })
            .await?;
        if !section_details.is_empty() && !no_section_lines.is_empty() {
            let mut detail = Object::new();
            detail.insert("id".to_string(), Value::Bool(false));
            detail.insert("name".to_string(), Value::from("No Section"));
            if show_prices {
                detail.insert(
                    "subtotal".to_string(),
                    Value::from(sum_mapped(&no_section_lines, "price_subtotal").await?),
                );
            }
            section_details.insert(0, Value::Object(detail));
        }
        Ok(Ret::Value(Value::from_vec(section_details)))
    }
}

odoo_orm::method! {
    /// `create_section(self, child_field, name, parent_id=None)`
    /// (product_catalog_mixin.py:129): create a new section in order.
    ///
    /// :param str child_field: Field name of the order's lines (e.g., 'order_line').
    /// :param str name: The name of the section to create.
    /// :param int parent_id: The id of the parent section.
    ///
    /// :return: A dictionary with newly created section's details.
    pub async fn create_section(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let child_field: String = p.get("child_field", String::new())?;
        let name: Value = p.get("name", Value::Null)?;
        let parent_id: Option<Value> = p.opt("parent_id")?;
        p.done()?;
        let recs = with_own_company(recs).await?;
        if !call_bool(&recs, "_has_sections", &[], &Object::new()).await? {
            return Err(OdooError::validation("This model does not support (sub)sections"));
        }
        let child_model = comodel_of(&recs, &child_field)?;
        let parent_field = inverse_name_of(&recs, &child_field)?;

        // Insert after last line of parent (or end of the order)
        let mut after_section_id = parent_id.clone().filter(|v| v.is_truthy());
        if after_section_id.is_none() {
            let lines = recs.recs(&child_field).await?.sorted(Some("sequence"), false).await?;
            let sections = lines
                .filtered(|line| {
                    Box::pin(async move {
                        Ok(value_eq(&line.get("display_type").await?, &v!("line_section")))
                    }) as BoxedPredicate<'_>
                })
                .await?;
            // `[-1:].id`: the last section, `False` when there is none
            after_section_id = if sections.is_empty() {
                None
            } else {
                Some(id_value(&sections.slice(sections.len() - 1, None))?)
            };
        }

        let new_section_sequence = call_value(
            &recs,
            "_prepare_lines_insertion",
            &[Value::from(child_field.clone())],
            &vals! {"after_section_id": after_section_id.unwrap_or(Value::Null)},
        )
        .await?;
        let child_model_recs = recs.model(&child_model);
        let quantity_field = call_value(&child_model_recs, "_get_quantity_field", &[], &Object::new()).await?;
        let mut create_vals = Object::new();
        create_vals.insert(parent_field, id_value(&recs)?);
        create_vals.insert("name".to_string(), name.clone());
        create_vals.insert(
            "display_type".to_string(),
            Value::from(if parent_id.as_ref().map(Value::is_truthy).unwrap_or(false) {
                "line_subsection"
            } else {
                "line_section"
            }),
        );
        create_vals.insert("sequence".to_string(), new_section_sequence);
        create_vals.insert(quantity_field.to_string(), Value::Int(0));
        let section = child_model_recs.create(vec![create_vals]).await?;

        let mut result = Object::new();
        result.insert("id".to_string(), id_value(&section)?);
        result.insert("subtotal".to_string(), Value::from(0.0));
        Ok(Ret::Value(Value::Object(result)))
    }
}

odoo_orm::method! {
    /// `_prepare_lines_insertion(self, child_field, after_section_id=None,
    /// into_section_id=False, lines_to_insert=None)`
    /// (product_catalog_mixin.py:169): the sequence the new lines have to
    /// take, shifting the existing ones after the gap.
    pub async fn prepare_lines_insertion(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let child_field: String = p.get("child_field", String::new())?;
        let after_section_id: Option<Value> = p.opt("after_section_id")?;
        let into_section_id: Value = p.get("into_section_id", Value::Bool(false))?;
        let lines_to_insert: Option<Value> = p.opt("lines_to_insert")?;
        p.done()?;
        let lines = recs.recs(&child_field).await?.sorted(Some("sequence"), false).await?;
        let last_line_before_gap: Option<Records> = if let Some(after) = after_section_id.filter(|v| v.is_truthy()) {
            // Insert after the last line of the (sub)section
            let section_line = lines.browse(ids_of_value(&after));
            let section_lines = recs_of_value(
                &call_value(&section_line, "_get_section_lines", &[], &Object::new()).await?,
                &lines,
            );
            let block = section_line.concat_one(&section_lines)?;
            if block.is_empty() { None } else { Some(block.slice(block.len() - 1, None)) }
        } else {
            // (into_section_id = False) => Insert before the first section
            // (into_section_id) => Insert before the section subsections (if any)
            // We do not call `_get_section_lines` as we only want the direct
            // descendents, to introduce the line before the subsections
            let into_section_id = if into_section_id.is_truthy() { into_section_id } else { Value::Bool(false) };
            let into_lines = lines.browse(ids_of_value(&into_section_id));
            let expected_parent = into_section_id.clone();
            let direct_children = lines
                .filtered(|line| {
                    let expected_parent = expected_parent.clone();
                    Box::pin(async move {
                        let parent = line.recs("parent_id").await?;
                        let parent_id = id_value(&parent)?;
                        let display_type = line.get("display_type").await?;
                        let is_section = value_eq(&display_type, &v!("line_section"))
                            || value_eq(&display_type, &v!("line_subsection"));
                        Ok(value_eq(&parent_id, &expected_parent) && !is_section)
                    }) as BoxedPredicate<'_>
                })
                .await?;
            let block = into_lines.union_one(&direct_children)?;
            if block.is_empty() { None } else { Some(block.slice(block.len() - 1, None)) }
        };

        let mut sequence_gap: i64 = 1;
        if let Some(last_line_before_gap) = &last_line_before_gap {
            // line_before_gap_index = lines._ids.index(last_line_before_gap.id)
            let last_id = last_line_before_gap.ids()[0].clone();
            let line_before_gap_index = lines
                .ids()
                .iter()
                .position(|id| *id == last_id)
                .ok_or_else(|| OdooError::internal("_prepare_lines_insertion: the last line before the gap is not in the lines"))?;
            // lines_to_move = lines[line_before_gap_index + 1 : len(lines)]
            let lines_to_move_all = lines.slice(line_before_gap_index + 1, None);
            if !lines_to_move_all.is_empty() {
                let mut lines_to_move = lines_to_move_all;
                if let Some(to_insert) = lines_to_insert.filter(|v| v.is_truthy()) {
                    let to_insert = recs_of_value(&to_insert, &lines);
                    sequence_gap = to_insert.len() as i64;
                    lines_to_move = lines_to_move.difference(&to_insert)?;
                }
                // self[child_field] = [Command.update(line.id,
                //     {'sequence': line.sequence + sequence_gap + 1}) for line in lines_to_move]
                let mut commands: Vec<Value> = Vec::new();
                for line in lines_to_move.iter() {
                    let line_id = db_id(&line.ids()[0])?;
                    let sequence = line.get("sequence").await?.as_i64().unwrap_or(0);
                    commands.push(command(odoo_orm::commands::update(
                        line_id,
                        vals! {"sequence": sequence + sequence_gap + 1},
                    )));
                }
                if !commands.is_empty() {
                    recs.set(&child_field, Value::from_vec(commands)).await?;
                }
            }
        }

        if let Some(last_line_before_gap) = &last_line_before_gap {
            // return last_line_before_gap.sequence + 1
            let sequence = last_line_before_gap.get("sequence").await?.as_i64().unwrap_or(0);
            return Ok(Ret::Value(Value::Int(sequence + 1)));
        }
        // Return default model sequence
        // lines.browse().default_get(['sequence']).get('sequence', 10)
        let defaults = call_object(&lines.browse(()), "default_get", &[v!(["sequence"])], &Object::new()).await?;
        let default_sequence = defaults.get("sequence").and_then(Value::as_i64).unwrap_or(10);
        Ok(Ret::Value(Value::Int(default_sequence)))
    }
}

odoo_orm::method! {
    /// `delete_section(self, child_field, section_id)`
    /// (product_catalog_mixin.py:216): delete the given section with all its
    /// children.
    ///
    /// :param string child_field: The field name of the lines in the order model.
    /// :param int section_id: The section id.
    pub async fn delete_section(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let child_field: String = p.get("child_field", String::new())?;
        let section_id: Value = p.get("section_id", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let recs = with_own_company(recs).await?;
        let comodel = comodel_of(&recs, &child_field)?;
        let section = recs.model(&comodel).browse(ids_of_value(&section_id)).exists().await?;
        if !section.is_empty() {
            let section_lines = recs_of_value(
                &call_value(&section, "_get_section_lines", &[], &Object::new()).await?,
                &section,
            );
            section.union_one(&section_lines)?.unlink().await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `duplicate_section(self, child_field, section_id)`
    /// (product_catalog_mixin.py:228): duplicate the given section with all
    /// its children.
    ///
    /// :param string child_field: The field name of the lines in the order model.
    /// :param int section_id: The section id.
    /// :return: A dictionary with the list of sections and the id of the
    ///          duplicated section.
    pub async fn duplicate_section(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let child_field: String = p.get("child_field", String::new())?;
        let section_id: Value = p.get("section_id", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let recs = with_own_company(recs).await?;
        let lines = recs.recs(&child_field).await?.sorted(Some("sequence"), false).await?;
        let section = lines.browse(ids_of_value(&section_id));
        let section_lines = recs_of_value(
            &call_value(&section, "_get_section_lines", &[], &Object::new()).await?,
            &lines,
        );
        let section_lines = section.concat_one(&section_lines)?.sorted(Some("sequence"), false).await?;
        let new_section_sequence = call_value(
            &recs,
            "_prepare_lines_insertion",
            &[Value::from(child_field.clone())],
            &vals! {
                "after_section_id": section_id.clone(),
                "lines_to_insert": rec_ids_value(&section_lines)?,
            },
        )
        .await?
        .as_i64()
        .ok_or_else(|| OdooError::internal("_prepare_lines_insertion did not return an integer"))?;

        // Insert duplicated block
        let copied_data = section_lines.copy_data(None).await?;
        let mut commands: Vec<Value> = Vec::new();
        for (index, line_data) in copied_data.iter().enumerate() {
            let mut data = line_data.clone().unwrap_or_default();
            data.insert("sequence".to_string(), Value::Int(new_section_sequence + index as i64));
            commands.push(command(odoo_orm::commands::create(data)));
        }
        recs.set(&child_field, Value::from_vec(commands)).await?;
        // new_lines = (self[child_field] - lines).sorted("sequence")
        let new_lines = recs.recs(&child_field).await?.difference(&lines)?;
        let new_lines = new_lines.sorted(Some("sequence"), false).await?;
        let duplicated_section_id = id_value(&new_lines.at(0)?)?;

        let mut result = Object::new();
        result.insert(
            "sections".to_string(),
            call_value(&recs, "_get_sections", &[Value::from(child_field)], &Object::new()).await?,
        );
        result.insert("duplicated_section_id".to_string(), duplicated_section_id);
        Ok(Ret::Value(Value::Object(result)))
    }
}

odoo_orm::method! {
    /// `rename_section(self, child_field, section_id, new_name)`
    /// (product_catalog_mixin.py:258): rename the given section.
    ///
    /// :param string child_field: The field name of the lines in the order model.
    /// :param int section_id: The section id.
    /// :param string new_name: The new name for the section.
    pub async fn rename_section(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let child_field: String = p.get("child_field", String::new())?;
        let section_id: Value = p.get("section_id", Value::Null)?;
        let new_name: Value = p.get("new_name", Value::Null)?;
        p.done()?;
        let recs = with_own_company(recs).await?;
        let section = recs.recs(&child_field).await?.browse(ids_of_value(&section_id));
        if !section.is_empty() {
            section.set("name", new_name).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `resequence_sections(self, child_field, moved_section_id,
    /// new_parent_section_id=None, previous_section_id=None)`
    /// (product_catalog_mixin.py:269): resequence the order content based on
    /// the new sequence order.
    ///
    /// 1) move a section after a section (or no section)
    /// 2) move a subsection after subsection (same or other parent)
    /// 3) move a subsection into another section (without subsections, or on
    ///    first place)
    ///
    /// :param str child_field: name of the one2many field holding the catalog
    ///                         lines.
    /// :param int moved_section_id: id of the moved section line
    /// :param int new_parent_section_id: id of the new parent line (for
    ///                         subsections)
    /// :param int previous_section_id: id of the previous (sub)section if any.
    pub async fn resequence_sections(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let child_field: String = p.get("child_field", String::new())?;
        let moved_section_id: Value = p.get("moved_section_id", Value::Null)?;
        let new_parent_section_id: Option<Value> = p.opt("new_parent_section_id")?;
        let previous_section_id: Option<Value> = p.opt("previous_section_id")?;
        p.done()?;
        recs.ensure_one()?;
        let recs = with_own_company(recs).await?;
        let lines = recs.recs(&child_field).await?.sorted(Some("sequence"), false).await?;
        let moved_section = lines.browse(ids_of_value(&moved_section_id));
        if moved_section.is_empty() {
            return Ok(Ret::None);
        }
        let moved_lines = recs_of_value(
            &call_value(&moved_section, "_get_section_lines", &[], &Object::new()).await?,
            &lines,
        );
        let section_lines = moved_section.concat_one(&moved_lines)?;
        let new_section_sequence = call_value(
            &recs,
            "_prepare_lines_insertion",
            &[Value::from(child_field.clone())],
            &vals! {
                "after_section_id": previous_section_id.unwrap_or(Value::Null),
                "into_section_id": new_parent_section_id.unwrap_or(Value::Bool(false)),
                "lines_to_insert": rec_ids_value(&section_lines)?,
            },
        )
        .await?
        .as_i64()
        .ok_or_else(|| OdooError::internal("_prepare_lines_insertion did not return an integer"))?;
        // self[child_field] = [Command.update(line.id,
        //     {"sequence": new_section_sequence + index}) for index, line in
        //     enumerate(section_lines)]
        let mut commands: Vec<Value> = Vec::new();
        for (index, line) in section_lines.iter().enumerate() {
            let line_id = db_id(&line.ids()[0])?;
            commands.push(command(odoo_orm::commands::update(
                line_id,
                vals! {"sequence": new_section_sequence + index as i64},
            )));
        }
        recs.set(&child_field, Value::from_vec(commands)).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::SelectionSpec;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    /// A fixture line model with `id` / `parent_id` / `display_type` / `name`,
    /// on a null-cursor environment: enough for the section predicates.
    fn fixture_env(model_name: &str, methods: Vec<Method>) -> (Environment, Arc<ModelClass>) {
        let mut class = ModelClass::new(model_name, ModelMeta::new(model_name));
        class.fields.insert("id".to_string(), FieldDef::id());
        let mut parent = FieldDef::many2one("parent_id", model_name);
        parent.setup_attrs(model_name, "parent_id");
        class.fields.insert("parent_id".to_string(), parent);
        let mut display_type = FieldDef::selection(
            "display_type",
            SelectionSpec::Static(
                [
                    ("line_section", "Section"),
                    ("line_subsection", "Subsection"),
                    ("product", "Product"),
                ]
                .iter()
                .map(|(v, l)| (v.to_string(), l.to_string()))
                .collect(),
            ),
        );
        display_type.setup_attrs(model_name, "display_type");
        class.fields.insert("display_type".to_string(), display_type);
        let mut name = FieldDef::char("name");
        name.setup_attrs(model_name, "name");
        class.fields.insert("name".to_string(), name);
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in methods {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        let mut registry = Registry::init("test_db", Vec::new());
        let class = Arc::new(class);
        registry.set_model(model_name, Arc::clone(&class));
        (Environment::null_cursor(Arc::new(registry)), class)
    }

    /// A saved line of the fixture (`id` stays a database id) with the given
    /// values in the cache.
    async fn line_of(env: &Environment, class: &Arc<ModelClass>, id: i64, values: Object) -> Records {
        let recs = Records::new(env.clone(), Arc::clone(class), vec![Id::Db(id)]);
        recs.update_cache(values, false).await.unwrap();
        recs
    }

    fn line_values(parent_id: Value, display_type: &str) -> Object {
        vals! {"parent_id": parent_id, "display_type": display_type}
    }

    #[tokio::test]
    async fn test_has_sections_is_false() {
        let (env, class) = fixture_env("product.catalog.mixin", ProductCatalogMixin.methods());
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        let ret = recs.call("_has_sections", &[], &Object::new()).await.unwrap();
        assert_eq!(into_value(ret), Value::Bool(false));
    }

    #[tokio::test]
    async fn test_is_line_in_section_direct_and_indirect_children() {
        let (env, class) = fixture_env("product.catalog.line.mixin", ProductCatalogLineMixin.methods());
        // 1: the section; 2: a direct product child; 4: a subsection under 1;
        // 3: a product under the subsection 4; 5: a product of another section
        let section = line_of(&env, &class, 1, line_values(Value::Bool(false), "line_section")).await;
        let _product = line_of(&env, &class, 2, line_values(v!(1), "product")).await;
        let _product = line_of(&env, &class, 3, line_values(v!(4), "product")).await;
        let subsection = line_of(&env, &class, 4, line_values(v!(1), "line_subsection")).await;
        let _product = line_of(&env, &class, 5, line_values(v!(2), "product")).await;

        // direct child: line 2 (parent_id == self)
        let line2 = section.browse(vec![Id::Db(2)]);
        let ret = section
            .call("_is_line_in_section", &[rec_ids_value(&line2).unwrap()], &Object::new())
            .await
            .unwrap();
        assert_eq!(into_value(ret), Value::Bool(true));
        // indirect child: line 3 under the subsection 4
        let line3 = section.browse(vec![Id::Db(3)]);
        let ret = section
            .call("_is_line_in_section", &[rec_ids_value(&line3).unwrap()], &Object::new())
            .await
            .unwrap();
        assert_eq!(into_value(ret), Value::Bool(true));
        // not a child: line 5 sits under line 2, and subsection 4 is not a
        // child of the section from its own point of view
        let line5 = section.browse(vec![Id::Db(5)]);
        let ret = section
            .call("_is_line_in_section", &[rec_ids_value(&line5).unwrap()], &Object::new())
            .await
            .unwrap();
        assert_eq!(into_value(ret), Value::Bool(false));
        let ret = subsection
            .call("_is_line_in_section", &[rec_ids_value(&line3).unwrap()], &Object::new())
            .await
            .unwrap();
        // the subsection only has the direct child 3
        assert_eq!(into_value(ret), Value::Bool(true));
        let line4_of_section = section.browse(vec![Id::Db(4)]);
        let ret = section
            .call("_is_line_in_section", &[rec_ids_value(&line4_of_section).unwrap()], &Object::new())
            .await
            .unwrap();
        assert_eq!(into_value(ret), Value::Bool(true));
    }

    #[tokio::test]
    async fn test_is_in_section_without_id_checks_the_parent() {
        let (env, class) = fixture_env("product.catalog.line.mixin", ProductCatalogLineMixin.methods());
        // 1: the section; 2: a product under it; 3: an orphan product;
        // 9: another section
        let _section = line_of(&env, &class, 1, line_values(Value::Bool(false), "line_section")).await;
        let _other = line_of(&env, &class, 9, line_values(Value::Bool(false), "line_section")).await;
        // a line without parent: in no section (section_id falsy)
        let orphan = line_of(&env, &class, 3, line_values(Value::Bool(false), "product")).await;
        let ret = orphan.call("_is_in_section", &[Value::Bool(false)], &Object::new()).await.unwrap();
        assert_eq!(into_value(ret), Value::Bool(true));
        // a line with a parent: not in "no section"
        let child = line_of(&env, &class, 2, line_values(v!(1), "product")).await;
        let ret = child.call("_is_in_section", &[Value::Bool(false)], &Object::new()).await.unwrap();
        assert_eq!(into_value(ret), Value::Bool(false));
        // a line under a section: in the section given by id
        let ret = child.call("_is_in_section", &[v!(1)], &Object::new()).await.unwrap();
        assert_eq!(into_value(ret), Value::Bool(true));
        // ... and not in another section
        let ret = child.call("_is_in_section", &[v!(9)], &Object::new()).await.unwrap();
        assert_eq!(into_value(ret), Value::Bool(false));
    }
}
