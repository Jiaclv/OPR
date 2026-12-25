//! Port of `odoo/addons/uom/models/res_groups.py` (13 lines) and
//! `odoo/addons/uom/models/uom_uom.py` (226 lines) (unit uom-mdl-res_groups):
//! the `res.groups` extension adding the `uom.group_uom` light group, and the
//! `uom.uom` model — the product units of measure with their conversion
//! factors.
//!
//! `UomUom` derives from `models.CachedModel` (unit orm-registry): the port
//! lists `models_cached::cached_model_methods()` in its `ModelDef::methods()`
//! and registers its `_cached_data_domain` / `_cached_data_fields` (the
//! `@property`) as the [`odoo_orm::models_cached::CachedSpec`] of the model.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec};
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::models_cached::{cached_model_methods, set_cached_spec, CachedSpec};
use odoo_orm::prelude::*;
use odoo_tools::float_utils::{self, RoundingMethod};

// ---------------------------------------------------------------------------
// res_groups.py
// ---------------------------------------------------------------------------

/// `res.groups` (res_groups.py:6): the `_inherit = 'res.groups'` extension
/// adding the unit-of-measure group to the light groups.
pub struct ResGroups;

impl ModelDef for ResGroups {
    fn module(&self) -> &'static str {
        "uom"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'res.groups'`, no `_name`: a pure extension.
        ModelMeta::extending(&["res.groups"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_light_group_xmlids", _get_light_group_xmlids)]
    }
}

odoo_orm::method! {
    /// `_get_light_group_xmlids(self)` (res_groups.py:9): the light group
    /// XML IDs of the base model plus `uom.group_uom`.
    pub async fn _get_light_group_xmlids(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Ret::Value(mut xmlids) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("_get_light_group_xmlids did not return a list"));
        };
        if let Value::Array(items) = &mut xmlids {
            items.push(v!("uom.group_uom"));
        }
        Ok(Ret::Value(xmlids))
    }
}

// ---------------------------------------------------------------------------
// uom_uom.py
// ---------------------------------------------------------------------------

/// `uom.uom` (uom_uom.py:17, a `models.CachedModel`): the product units of
/// measure. Master data: a handful of records, read on every price
/// computation, and almost never written.
pub struct UomUom;

impl ModelDef for UomUom {
    fn module(&self) -> &'static str {
        "uom"
    }

    fn meta(&self) -> ModelMeta {
        // `_cached_data_domain` (the `CachedModel` default, `[]`) and
        // `_cached_data_fields` (the `@property`, uom_uom.py:26-28) are the
        // port's `CachedSpec`, registered here: the registry composition calls
        // `meta()` for every registry build, like Python declares the class
        // attributes at import time.
        set_cached_spec(
            "uom.uom",
            CachedSpec {
                cached_data_domain: v!([]),
                cached_data_fields: vec![
                    "name".to_string(),
                    "active".to_string(),
                    "relative_uom_id".to_string(),
                    "relative_factor".to_string(),
                    "factor".to_string(),
                    "related_uom_ids".to_string(),
                ],
            },
        );
        ModelMeta::new("uom.uom")
            .description("Product Unit of Measure")
            .order("sequence, relative_uom_id, id")
            .parent_store()
            .sql_constraint(SqlConstraint::new(
                "_factor_gt_zero",
                "CHECK (relative_factor!=0)",
                "The conversion ratio for a unit of measure cannot be 0!",
            ))
        // `_parent_name = 'relative_uom_id'` (uom_uom.py:20) has no slot in
        // `ModelMeta`: `ModelClass::parent_name` defaults to `'parent_id'` and
        // is not settable from a `ModelDef` (see the unit status file).
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Unit Name").required(true).translate(true),
            FieldDef::integer("sequence")
                .compute("_compute_sequence")
                .store(true)
                .readonly(false)
                .precompute(true),
            // `digits=0`: force NUMERIC with unlimited precision
            FieldDef::float("relative_factor")
                .string("Contains")
                .default(v!(1.0))
                .digits(false)
                .required(true)
                .help("How much bigger or smaller this unit is compared to the reference UoM for this unit"),
            FieldDef::boolean("active").string("Active").default(v!(true))
                .help("Uncheck the active field to disable a unit of measure without deleting it."),
            FieldDef::many2one("relative_uom_id", "uom.uom")
                .string("Reference Unit")
                .ondelete("cascade")
                .index(IndexSpec::BTreeNotNull),
            FieldDef::one2many("related_uom_ids", "uom.uom", "relative_uom_id").string("Related UoMs"),
            FieldDef::float("factor")
                .string("Absolute Quantity")
                .digits(false)
                .compute("_compute_factor")
                .recursive(true)
                .store(true),
            FieldDef::char("parent_path").index(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        let mut methods = vec![
            // === COMPUTE METHODS === #
            Method::new("_compute_sequence", _compute_sequence).depends(&["relative_factor"]),
            Method::new("_compute_factor", _compute_factor)
                .depends(&["relative_factor", "relative_uom_id", "relative_uom_id.factor"]),
            // === ONCHANGE METHODS === #
            Method::new("_onchange_critical_fields", _onchange_critical_fields).onchange(&["relative_factor"]),
            // === CONSTRAINT METHODS === #
            Method::new("_check_factor", _check_factor).constrains(&["relative_factor", "relative_uom_id"]),
            // === CRUD METHODS === #
            Method::new("_unlink_except_master_data", _unlink_except_master_data).ondelete(false),
            // === BUSINESS METHODS === #
            Method::new("round", round),
            Method::new("compare", compare),
            Method::new("is_zero", is_zero),
            Method::new("_compute_display_name", _compute_display_name)
                .depends(&["name", "relative_factor", "relative_uom_id"])
                .depends_context(&["formatted_display_name"]),
            Method::new("_compute_quantity", _compute_quantity),
            Method::new("_check_qty", _check_qty),
            Method::new("_compute_price", _compute_price),
            Method::new("_filter_protected_uoms", _filter_protected_uoms),
            Method::new("_has_common_reference", _has_common_reference),
            Method::new("_unprotected_uom_xml_ids", _unprotected_uom_xml_ids),
        ];
        // the `CachedModel` additions (`_cached_data`, `_fetch_field`, `exists`,
        // `get_all`), inherited like the Python base class provides them
        methods.extend(cached_model_methods());
        methods
    }
}

odoo_orm::method! {
    /// `_unprotected_uom_xml_ids(self)` (uom_uom.py:30): the UoM XML IDs that
    /// are not protected by default. Note: some of these may be protected via
    /// overrides in other modules.
    pub async fn _unprotected_uom_xml_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from_vec([
            v!("product_uom_hour"),
            v!("product_uom_dozen"),
            v!("product_uom_pack_6"),
        ])))
    }
}

// === COMPUTE METHODS === #

odoo_orm::method! {
    /// `_compute_sequence(self)` (uom_uom.py:59, `@api.depends('relative_factor')`).
    pub async fn _compute_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for uom in recs.iter() {
            // Only set a default sequence before the record creation, or on
            // module update if there is no value.
            if uom.id()?.is_truthy() && uom.get("sequence").await?.is_truthy() {
                continue;
            }
            let relative_factor = as_float(&uom.get("relative_factor").await?)?;
            let sequence = (relative_factor * 100.0) as i64; // Python int() truncates
            uom.set("sequence", Value::Int(sequence.min(1000))).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_factor(self)` (uom_uom.py:68,
    /// `@api.depends('relative_factor', 'relative_uom_id',
    /// 'relative_uom_id.factor')`).
    pub async fn _compute_factor(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for uom in recs.iter() {
            if uom.get("relative_uom_id").await?.is_truthy() {
                let relative_factor = as_float(&uom.get("relative_factor").await?)?;
                let parent_factor = as_float(&uom.recs("relative_uom_id").await?.get("factor").await?)?;
                uom.set("factor", relative_factor * parent_factor).await?;
            } else {
                let relative_factor = as_float(&uom.get("relative_factor").await?)?;
                uom.set("factor", relative_factor).await?;
            }
        }
        Ok(Ret::None)
    }
}

// === ONCHANGE METHODS === #

odoo_orm::method! {
    /// `_onchange_critical_fields(self)` (uom_uom.py:78,
    /// `@api.onchange('relative_factor')`): warn when a critical field of a
    /// protected unit changes more than a day after its creation.
    pub async fn _onchange_critical_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Ret::Records(locked_uoms) = recs.call("_filter_protected_uoms", &[], &Object::new()).await? else {
            return Err(OdooError::internal("_filter_protected_uoms did not return a recordset"));
        };
        if locked_uoms.is_empty() {
            return Ok(Ret::None);
        }
        // `self.create_date < (fields.Datetime.now() - timedelta(days=1))`
        let Some(create_date) = recs.get("create_date").await?.as_datetime() else {
            return Err(OdooError::internal(
                "'<' not supported between instances of 'bool' and 'datetime.datetime' (create_date)",
            ));
        };
        let cutoff = odoo_orm::fields_temporal::datetime_now() - chrono::Duration::days(1);
        if create_date < cutoff {
            let name = recs.get("name").await?.to_string();
            return Ok(Ret::Value(v!({"warning": v!({
                "title": format!("Warning for {name}"),
                "message": format!(
                    "Some critical fields have been modified on {name}.\n\
                     Note that existing data WON'T be updated by this change.\n\n\
                     As units of measure impact the whole system, this may cause critical issues.\n\
                     Therefore, changing core units of measure in a running database is not recommended."
                ),
            })})));
        }
        Ok(Ret::None)
    }
}

// === CONSTRAINT METHODS === #

odoo_orm::method! {
    /// `_check_factor(self)` (uom_uom.py:96,
    /// `@api.constrains('relative_factor', 'relative_uom_id')`).
    pub async fn _check_factor(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for uom in recs.iter() {
            if !uom.get("relative_uom_id").await?.is_truthy()
                && !uom.get("relative_factor").await?.py_eq(&v!(1.0))
            {
                return Err(OdooError::user("Reference unit of measure is missing."));
            }
        }
        Ok(Ret::None)
    }
}

// === CRUD METHODS === #

odoo_orm::method! {
    /// `_unlink_except_master_data(self)` (uom_uom.py:104,
    /// `@api.ondelete(at_uninstall=False)`): the units used by the system
    /// cannot be deleted.
    pub async fn _unlink_except_master_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Ret::Records(locked_uoms) = recs.call("_filter_protected_uoms", &[], &Object::new()).await? else {
            return Err(OdooError::internal("_filter_protected_uoms did not return a recordset"));
        };
        if !locked_uoms.is_empty() {
            let names = locked_uoms.mapped("name").await?;
            let joined = names
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(OdooError::user(format!(
                "The following units of measure are used by the system and cannot be deleted: {joined}\n\
                 You can archive them instead."
            )));
        }
        Ok(Ret::None)
    }
}

// === BUSINESS METHODS === #

/// `precision_get('Product Unit')`: the 'Product Unit' decimal precision
/// (`self.env['decimal.precision'].precision_get('Product Unit')`).
async fn product_unit_digits(recs: &Records) -> OdooResult<i64> {
    let ret = recs
        .model("decimal.precision")
        .call("precision_get", &[v!("Product Unit")], &Object::new())
        .await?;
    let Ret::Value(digits) = ret else {
        return Err(OdooError::internal("precision_get did not return a value"));
    };
    digits.to_i64().ok_or_else(|| OdooError::internal("precision_get did not return an int"))
}

/// The Python `RoundingMethod` literal
/// (`Literal['UP', 'DOWN', 'HALF-UP', 'HALF-DOWN', 'HALF-EVEN']`) as data.
fn rounding_method_from_str(rounding_method: &str) -> OdooResult<RoundingMethod> {
    match rounding_method {
        "UP" => Ok(RoundingMethod::Up),
        "DOWN" => Ok(RoundingMethod::Down),
        "HALF-UP" => Ok(RoundingMethod::HalfUp),
        "HALF-DOWN" => Ok(RoundingMethod::HalfDown),
        "HALF-EVEN" => Ok(RoundingMethod::HalfEven),
        other => Err(OdooError::internal(format!(
            "Invalid rounding method {other:?}, must be 'UP', 'DOWN', 'HALF-UP', 'HALF-DOWN' or 'HALF-EVEN'"
        ))),
    }
}

odoo_orm::method! {
    /// `round(self, value, rounding_method='HALF-UP')` (uom_uom.py:114): round
    /// the value using the 'Product Unit' precision.
    pub async fn round(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: f64 = p.get("value", 0.0)?;
        let rounding_method: String = p.get("rounding_method", "HALF-UP".to_string())?;
        p.done()?;
        let digits = product_unit_digits(recs).await?;
        let rounded = float_utils::float_round(
            value,
            Some(digits),
            None,
            rounding_method_from_str(&rounding_method)?,
        )?;
        Ok(Ret::Value(rounded.into()))
    }
}

odoo_orm::method! {
    /// `compare(self, value1, value2)` (uom_uom.py:119): compare two measures
    /// after rounding them with the 'Product Unit' precision.
    ///
    /// :param value1: origin value to compare
    /// :param value2: value to compare to
    /// :return: -1, 0 or 1, if ``value1`` is lower than, equal to, or greater
    ///     than ``value2``.
    pub async fn compare(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value1: f64 = p.get("value1", 0.0)?;
        let value2: f64 = p.get("value2", 0.0)?;
        p.done()?;
        let digits = product_unit_digits(recs).await?;
        let result = float_utils::float_compare(value1, value2, Some(digits), None)?;
        Ok(Ret::Value(Value::Int(result as i64)))
    }
}

odoo_orm::method! {
    /// `is_zero(self, value)` (uom_uom.py:129): check if the value is zero
    /// after rounding with the 'Product Unit' precision.
    pub async fn is_zero(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: f64 = p.get("value", 0.0)?;
        p.done()?;
        let digits = product_unit_digits(recs).await?;
        let result = float_utils::float_is_zero(value, Some(digits), None)?;
        Ok(Ret::Value(result.into()))
    }
}

odoo_orm::method! {
    /// `_compute_display_name(self)` (uom_uom.py:136,
    /// `@api.depends('name', 'relative_factor', 'relative_uom_id')
    /// @api.depends_context('formatted_display_name')`): append the reference
    /// unit and factor to the display name when asked.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        cx.call_super(recs, args, kwargs).await?;
        let formatted = recs
            .env()
            .context()
            .get("formatted_display_name")
            .map(Value::is_truthy)
            .unwrap_or(false);
        if formatted {
            for uom in recs.iter() {
                if uom.get("relative_uom_id").await?.is_truthy() {
                    let name = uom.get("name").await?.to_string();
                    let relative_factor = uom.get("relative_factor").await?.to_string();
                    let reference_name = uom.recs("relative_uom_id").await?.get("name").await?.to_string();
                    uom.set(
                        "display_name",
                        format!("{name}\t--{relative_factor} {reference_name}--"),
                    )
                    .await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_quantity(self, qty, to_unit, round=True,
    /// rounding_method='UP', raise_if_failure=True)` (uom_uom.py:142):
    /// convert the given quantity from the current UoM `self` into a given
    /// one.
    ///
    /// :param qty: the quantity to convert
    /// :param to_unit: the destination UomUom record (uom.uom)
    /// :param raise_if_failure: only if the conversion is not possible
    ///     - if true, raise an exception if the conversion is not possible
    ///         (different UomUom category),
    ///     - otherwise, return the initial quantity
    ///
    /// Deviation: `to_unit` travels as ids (the recordsets cross the dynamic
    /// call boundary as ids, contract §14).
    pub async fn _compute_quantity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let qty: Value = p.get("qty", Value::Null)?;
        let to_unit_value: Value = p.get("to_unit", null)?;
        let round: bool = p.get("round", true)?;
        let rounding_method: String = p.get("rounding_method", "UP".to_string())?;
        let raise_if_failure: bool = p.get("raise_if_failure", true)?;
        p.done()?;
        let _ = raise_if_failure; // the conversion failure case does not occur here
        if recs.is_empty() || !qty.is_truthy() {
            return Ok(Ret::Value(qty));
        }
        recs.ensure_one()?;
        let to_unit = browse_ids_value(recs, &to_unit_value);

        let amount: f64 = if *recs == to_unit {
            as_float(&qty)?
        } else {
            let self_factor = as_float(&recs.get("factor").await?)?;
            let mut amount = as_float(&qty)? * self_factor;
            if to_unit_value.is_truthy() {
                let to_unit_factor = as_float(&to_unit.get("factor").await?)?;
                amount /= to_unit_factor;
            }
            amount
        };

        if to_unit_value.is_truthy() && round {
            let digits = product_unit_digits(recs).await?;
            let amount = float_utils::float_round(
                amount,
                Some(digits),
                None,
                rounding_method_from_str(&rounding_method)?,
            )?;
            return Ok(Ret::Value(amount.into()));
        }

        Ok(Ret::Value(amount.into()))
    }
}

odoo_orm::method! {
    /// `_check_qty(self, product_qty, uom_id, rounding_method="HALF-UP")`
    /// (uom_uom.py:174): check if product_qty in given uom is a multiple of
    /// the packaging qty. If not, rounding the product_qty to closest multiple
    /// of the packaging qty according to the rounding_method "UP", "HALF-UP or
    /// "DOWN".
    pub async fn _check_qty(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_qty: f64 = p.get("product_qty", 0.0)?;
        let uom_id_value: Value = p.get("uom_id", null)?;
        let rounding_method: String = p.get("rounding_method", "HALF-UP".to_string())?;
        p.done()?;
        recs.ensure_one()?;
        let uom = browse_ids_value(recs, &uom_id_value);
        let Ret::Value(packaging_qty_value) = recs
            .call("_compute_quantity", &[v!(1.0), uom_id_value.clone()], &Object::new())
            .await?
        else {
            return Err(OdooError::internal("_compute_quantity did not return a value"));
        };
        let packaging_qty = as_float(&packaging_qty_value)?;
        if *recs == uom {
            return Ok(Ret::Value(product_qty.into()));
        }
        // We do not use the modulo operator to check if qty is a mltiple of q.
        // Indeed the quantity per package might be a float, leading to
        // incorrect results. For example:
        // 8 % 1.6 = 1.5999999999999996
        // 5.4 % 1.8 = 2.220446049250313e-16
        if product_qty != 0.0 && packaging_qty != 0.0 {
            let rounded = float_utils::float_round(
                product_qty / packaging_qty,
                None,
                Some(1.0),
                rounding_method_from_str(&rounding_method)?,
            )?;
            return Ok(Ret::Value((rounded * packaging_qty).into()));
        }
        Ok(Ret::Value(product_qty.into()))
    }
}

odoo_orm::method! {
    /// `_compute_price(self, price, to_unit)` (uom_uom.py:192). `to_unit`
    /// travels as ids (contract §14).
    pub async fn _compute_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let price: Value = p.get("price", Value::Null)?;
        let to_unit_value: Value = p.get("to_unit", null)?;
        p.done()?;
        recs.ensure_one()?;
        let to_unit = browse_ids_value(recs, &to_unit_value);
        if recs.is_empty() || !price.is_truthy() || !to_unit_value.is_truthy() || *recs == to_unit {
            return Ok(Ret::Value(price));
        }
        let to_unit_factor = as_float(&to_unit.get("factor").await?)?;
        let self_factor = as_float(&recs.get("factor").await?)?;
        let amount = as_float(&price)? * to_unit_factor / self_factor;
        Ok(Ret::Value(amount.into()))
    }
}

odoo_orm::method! {
    /// `_filter_protected_uoms(self)` (uom_uom.py:201): verifies self does not
    /// contain protected uoms.
    pub async fn _filter_protected_uoms(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Ret::Value(unprotected) = recs.call("_unprotected_uom_xml_ids", &[], &Object::new()).await? else {
            return Err(OdooError::internal("_unprotected_uom_xml_ids did not return a list"));
        };
        let ids = recs.int_ids()?;
        let domain = v!([
            v!(["model", "=", recs.model_name()]),
            v!(["res_id", "in", Value::from_vec(ids.iter().map(|id| Value::Int(*id)))]),
            v!(["module", "=", "uom"]),
            v!(["name", "not in", unprotected]),
        ]);
        let linked_model_data = recs
            .model("ir.model.data")
            .sudo(true)
            .search(&domain, 0, None, None)
            .await?;
        if linked_model_data.is_empty() {
            return Ok(Ret::Records(recs.browse(())));
        }
        // `self.browse(set(linked_model_data.mapped('res_id')))` — the port
        // keeps the first-seen order of the ids (Python's set order is
        // arbitrary anyway).
        let res_ids = linked_model_data.mapped("res_id").await?;
        let mut protected_ids: Vec<Id> = Vec::new();
        for id in res_ids {
            let Some(id) = id.to_i64() else { continue };
            let id = Id::Db(id);
            if !protected_ids.contains(&id) {
                protected_ids.push(id);
            }
        }
        Ok(Ret::Records(recs.browse(protected_ids)))
    }
}

odoo_orm::method! {
    /// `_has_common_reference(self, other_uom)` (uom_uom.py:214): check if
    /// `self` and `other_uom` have a common reference unit. `other_uom`
    /// travels as ids (contract §14).
    pub async fn _has_common_reference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let other_uom_value: Value = p.get("other_uom", null)?;
        p.done()?;
        recs.ensure_one()?;
        let other_uom = browse_ids_value(recs, &other_uom_value);
        other_uom.ensure_one()?;
        let self_path = parent_path_segments(recs.get("parent_path").await?)?;
        let other_path = parent_path_segments(other_uom.get("parent_path").await?)?;
        let mut common_path = Vec::new();
        for (self_parent, other_parent) in self_path.iter().zip(other_path.iter()) {
            if self_parent == other_parent {
                common_path.push(self_parent);
            } else {
                break;
            }
        }
        Ok(Ret::Value(Value::from(!common_path.is_empty())))
    }
}

/// `browse(ids)` from an ids value (the shape recordsets take across a
/// dynamic call): an `Int`, a list of `Int`s, or `None`.
fn browse_ids_value(recs: &Records, value: &Value) -> Records {
    let ids: Vec<Id> = match value {
        Value::Null => Vec::new(),
        value => value
            .to_ids()
            .unwrap_or_default()
            .into_iter()
            .map(Id::Db)
            .collect(),
    };
    recs.browse(ids)
}

/// `float(value)`: the f64 of a numeric value; an internal error where Python
/// would raise.
fn as_float(value: &Value) -> OdooResult<f64> {
    value
        .to_f64()
        .ok_or_else(|| OdooError::internal(format!("expected a float, got {}", value.py_repr())))
}

/// `parent_path.split('/')` on a `Char` value; a falsy parent_path is the
/// Python `AttributeError` on `False.split`.
fn parent_path_segments(value: Value) -> OdooResult<Vec<String>> {
    value
        .as_str()
        .map(|path| path.split('/').map(str::to_string).collect())
        .ok_or_else(|| {
            OdooError::internal(format!("'bool' object has no attribute 'split' (parent_path={})", value.py_repr()))
        })
}

/// The classes of this unit file, in the order of the Python files (res_groups
/// first, then uom_uom), for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResGroups), Arc::new(UomUom)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo::init::SUPERUSER_ID;
    use odoo::sql_db::Cursor;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::MethodSpec;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;

    /// The `uom.uom` class composed from the `ModelDef`, with the base method
    /// chains installed (no database involved).
    fn uom_class() -> ModelClass {
        let def = UomUom;
        let mut class = ModelClass::new("uom.uom", def.meta());
        class.meta.log_access = false; // the fixture adds no log-access columns
        let mut id = FieldDef::id();
        id.setup_attrs("uom.uom", "id");
        class.fields.insert("id".into(), id);
        // `display_name`, added by the registry composition in a real registry
        let mut display_name = FieldDef::char("display_name").compute("_compute_display_name");
        display_name.setup_attrs("uom.uom", "display_name");
        class.fields.insert("display_name".into(), display_name);
        for field in def.fields() {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("uom.uom", &name);
            class.fields.insert(name, field);
        }
        install_methods(class, def.methods())
    }

    /// Install the base chains plus the given methods on a class, like the
    /// registry composition does (most derived first).
    fn install_methods(mut class: ModelClass, extra: Vec<Method>) -> ModelClass {
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        // the unit's methods first (most derived), then the base model ones
        for method in extra {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods)));
        }
        class
    }

    /// A registry with `uom.uom` and a `decimal.precision` stub answering
    /// `'Product Unit' -> 2` digits (the standard database value).
    fn test_registry() -> Arc<Registry> {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("uom.uom", Arc::new(uom_class()));

        // an empty `ir.model.data`, so `_filter_protected_uoms` can run its
        // search (the null cursor answers no rows: no uom is protected)
        let mut class = ModelClass::new("ir.model.data", ModelMeta::new("ir.model.data"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name").store(true));
        class.fields.insert("module".into(), FieldDef::char("module").store(true));
        class.fields.insert("model".into(), FieldDef::char("model").store(true));
        class.fields.insert("res_id".into(), FieldDef::integer("res_id").store(true));
        registry.set_model("ir.model.data", Arc::new(install_methods(class, Vec::new())));

        // decimal.precision stub: precision_get('Product Unit') -> 2
        odoo_orm::method! {
            async fn precision_get_stub(recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                let mut p = Params::new(args, _kwargs);
                let application: String = p.get("application", String::new())?;
                p.done()?;
                let _ = recs;
                Ok(Ret::Value(match application.as_str() {
                    "Product Unit" => v!(2),
                    _ => v!(1),
                }))
            }
        }
        let mut class = ModelClass::new("decimal.precision", ModelMeta::new("decimal.precision"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        let class = install_methods(class, vec![Method::new("precision_get", precision_get_stub)]);
        registry.set_model("decimal.precision", Arc::new(class));

        Arc::new(registry)
    }

    /// An environment on the null cursor: the statements succeed and the
    /// selects return no rows, so the control flow runs without a database.
    fn test_env() -> Environment {
        Environment::new(Cursor::null("test_db"), SUPERUSER_ID, Object::new(), true, test_registry()).unwrap()
    }

    fn uom_recs(env: &Environment, ids: &[i64]) -> Records {
        env.model("uom.uom").browse(ids.iter().map(|id| Id::Db(*id)).collect::<Vec<_>>())
    }

    async fn call(recs: &Records, method: &str, args: &[Value]) -> OdooResult<Ret> {
        recs.call(method, args, &Object::new()).await
    }

    /// Put a value straight into the field cache (`Cache::set`, not dirty):
    /// the fixture-side stand-in for a value read from the database. `write`
    /// cannot do it for every field here — `parent_path` is one of the
    /// `bad_names` `write()` drops, and the translated `name` waits for the
    /// translation machinery of unit orm-crud.
    async fn seed(env: &Environment, recs: &Records, fname: &str, value: Value) {
        let field = recs.class().get_field(fname).unwrap();
        env.cache().set(recs, field, value, false).await.unwrap();
    }

    // -- defs / meta / registration -----------------------------------------

    #[test]
    fn test_defs_order_and_metas() {
        let defs = defs();
        assert_eq!(defs.len(), 2);
        // res_groups.py first: the pure res.groups extension
        let meta = defs[0].meta();
        assert_eq!(defs[0].module(), "uom");
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.groups".to_string()]);
        // then uom_uom.py: the defining class
        let meta = defs[1].meta();
        assert_eq!(meta.name.as_deref(), Some("uom.uom"));
        assert_eq!(meta.description.as_deref(), Some("Product Unit of Measure"));
        assert_eq!(meta.order.as_deref(), Some("sequence, relative_uom_id, id"));
        assert!(meta.parent_store);
        assert_eq!(meta.sql_constraints.len(), 1);
        let constraint = &meta.sql_constraints[0];
        assert_eq!(constraint.name, "_factor_gt_zero");
        assert_eq!(constraint.definition, "CHECK (relative_factor!=0)");
        assert_eq!(constraint.message, "The conversion ratio for a unit of measure cannot be 0!");
    }

    #[test]
    fn test_cached_spec_registration() {
        // touching the meta registers the CachedModel spec of uom.uom
        let _ = UomUom.meta();
        let spec = odoo_orm::models_cached::cached_spec("uom.uom").expect("spec registered");
        assert!(spec.cached_data_domain.is_empty());
        assert_eq!(
            spec.cached_data_fields,
            vec![
                "name".to_string(),
                "active".to_string(),
                "relative_uom_id".to_string(),
                "relative_factor".to_string(),
                "factor".to_string(),
                "related_uom_ids".to_string(),
            ]
        );
        // `_clear_cache_on_fields` is the cached fields themselves
        assert_eq!(spec.clear_cache_on_fields(), spec.cached_data_fields.as_slice());
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let def = UomUom;
        let fields = def.fields();
        let by_name = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        let name = by_name("name");
        assert_eq!(name.ty.python_name(), "char");
        assert_eq!(name.required, Some(true));
        assert!(name.is_translated());
        let sequence = by_name("sequence");
        assert_eq!(sequence.compute.as_ref().and_then(MethodSpec::as_name), Some("_compute_sequence"));
        assert_eq!(sequence.store, Some(true));
        assert_eq!(sequence.readonly, Some(false));
        assert_eq!(sequence.precompute, Some(true));
        let relative_factor = by_name("relative_factor");
        assert_eq!(relative_factor.string.as_deref(), Some("Contains"));
        assert!(matches!(
            relative_factor.args,
            odoo_orm::fields::FieldArgs::Float { digits: Some(odoo_orm::fields::FloatDigits::NoPrecision), .. }
        ));
        let relative_uom = by_name("relative_uom_id");
        assert_eq!(relative_uom.comodel(), Some("uom.uom"));
        assert!(matches!(
            relative_uom.args,
            odoo_orm::fields::FieldArgs::Many2one { ondelete: Some(ref ondelete), .. } if ondelete == "cascade"
        ));
        assert_eq!(relative_uom.index, Some(odoo_orm::fields::IndexSpec::BTreeNotNull));
        let factor = by_name("factor");
        assert_eq!(factor.compute.as_ref().and_then(MethodSpec::as_name), Some("_compute_factor"));
        assert_eq!(factor.recursive, Some(true));
        assert_eq!(factor.store, Some(true));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = UomUom.methods();
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        assert!(flags_of("_compute_sequence").depends == vec!["relative_factor".to_string()]);
        assert!(
            flags_of("_compute_factor").depends
                == vec![
                    "relative_factor".to_string(),
                    "relative_uom_id".to_string(),
                    "relative_uom_id.factor".to_string()
                ]
        );
        assert!(flags_of("_onchange_critical_fields").onchange == vec!["relative_factor".to_string()]);
        assert!(
            flags_of("_check_factor").constrains
                == vec!["relative_factor".to_string(), "relative_uom_id".to_string()]
        );
        let ondelete = flags_of("_unlink_except_master_data").ondelete.expect("@api.ondelete");
        assert!(!ondelete.at_uninstall);
        // the CachedModel additions are inherited
        assert!(methods.iter().any(|m| m.name == "_cached_data"));
        assert!(methods.iter().any(|m| m.name == "_fetch_field"));
        assert!(methods.iter().any(|m| m.name == "exists"));
        assert!(methods.iter().any(|m| m.name == "get_all"));
    }

    // -- res.groups extension ------------------------------------------------

    #[tokio::test]
    async fn test_light_group_xmlids_appends_uom_group() {
        // a base `res.groups` whose `_get_light_group_xmlids` answers the base
        // list; the uom extension (most derived) appends 'uom.group_uom'
        odoo_orm::method! {
            async fn base_light_groups(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                Ok(Ret::Value(v!(["base.group_user", "base.group_public"])))
            }
        }
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.groups", ModelMeta::new("res.groups"));
        class.fields.insert("id".into(), FieldDef::id());
        // the chain is most derived first: the uom extension, then the base
        let class = install_methods(class, vec![
            Method::new("_get_light_group_xmlids", _get_light_group_xmlids),
            Method::new("_get_light_group_xmlids", base_light_groups),
        ]);
        registry.set_model("res.groups", Arc::new(class));
        let env = Environment::detached(registry.into());
        let ret = env
            .model("res.groups")
            .call("_get_light_group_xmlids", &[], &Object::new())
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(
            value.as_array().unwrap(),
            &[v!("base.group_user"), v!("base.group_public"), v!("uom.group_uom")]
        );
    }

    // -- computes ------------------------------------------------------------

    #[tokio::test]
    async fn test_compute_sequence_defaults_before_creation() {
        let env = test_env();
        let recs = env
            .model("uom.uom")
            .new_record(vals! {"relative_factor": v!(2.5)}, None, None)
            .await
            .unwrap();
        // a new record has no id and no sequence: the default is computed
        call(&recs, "_compute_sequence", &[]).await.unwrap();
        assert_eq!(recs.get("sequence").await.unwrap(), v!(250));
        // capped at 1000
        let recs = env
            .model("uom.uom")
            .new_record(vals! {"relative_factor": v!(50.0)}, None, None)
            .await
            .unwrap();
        call(&recs, "_compute_sequence", &[]).await.unwrap();
        assert_eq!(recs.get("sequence").await.unwrap(), v!(1000));
    }

    #[tokio::test]
    async fn test_compute_sequence_keeps_existing_values() {
        let env = test_env();
        let recs = uom_recs(&env, &[7]);
        seed(&env, &recs, "sequence", v!(5)).await;
        seed(&env, &recs, "relative_factor", v!(2.5)).await;
        call(&recs, "_compute_sequence", &[]).await.unwrap();
        // an existing record with a sequence is skipped
        assert_eq!(recs.get("sequence").await.unwrap(), v!(5));
    }

    #[tokio::test]
    async fn test_compute_factor_with_and_without_reference() {
        let env = test_env();
        // `uom.relative_uom_id.factor` — with a reference unit
        let recs = uom_recs(&env, &[1]);
        seed(&env, &recs, "relative_factor", v!(1000.0)).await;
        let parent = uom_recs(&env, &[2]);
        seed(&env, &parent, "factor", v!(0.5)).await;
        seed(&env, &recs, "relative_uom_id", v!(2)).await;
        call(&recs, "_compute_factor", &[]).await.unwrap();
        assert_eq!(recs.get("factor").await.unwrap(), v!(500.0));
        // without a reference unit: the factor is the relative factor
        let recs = uom_recs(&env, &[3]);
        seed(&env, &recs, "relative_factor", v!(1000.0)).await;
        seed(&env, &recs, "relative_uom_id", null).await;
        call(&recs, "_compute_factor", &[]).await.unwrap();
        assert_eq!(recs.get("factor").await.unwrap(), v!(1000.0));
    }

    #[tokio::test]
    async fn test_check_factor_requires_a_reference_or_factor_one() {
        let env = test_env();
        // no reference unit and a factor other than 1.0
        let recs = uom_recs(&env, &[1]);
        seed(&env, &recs, "relative_uom_id", null).await;
        seed(&env, &recs, "relative_factor", v!(2.0)).await;
        let err = call(&recs, "_check_factor", &[]).await.unwrap_err();
        assert!(err.is_user_error(), "{err}");
        assert!(err.to_string().contains("Reference unit of measure is missing."), "{err}");
        // factor 1.0 without a reference unit is fine
        seed(&env, &recs, "relative_factor", v!(1.0)).await;
        call(&recs, "_check_factor", &[]).await.unwrap();
        // a reference unit is fine
        seed(&env, &recs, "relative_uom_id", v!(2)).await;
        seed(&env, &recs, "relative_factor", v!(2.0)).await;
        call(&recs, "_check_factor", &[]).await.unwrap();
    }

    #[tokio::test]
    async fn test_unlink_except_master_data_without_protected_uoms() {
        // on the null cursor the ir.model.data search returns nothing, so no
        // uom is protected and the ondelete hook passes
        let env = test_env();
        let recs = uom_recs(&env, &[1, 2]);
        call(&recs, "_unlink_except_master_data", &[]).await.unwrap();
    }

    // -- business methods ----------------------------------------------------

    #[tokio::test]
    async fn test_round_compare_is_zero_use_the_product_unit_precision() {
        let env = test_env();
        let recs = uom_recs(&env, &[1]);
        // 'Product Unit' precision is 2 digits in the fixture
        let ret = call(&recs, "round", &[v!(2.6666)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(2.67));
        let ret = call(&recs, "round", &[v!(2.6666), v!("DOWN")]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(2.66));
        let ret = call(&recs, "compare", &[v!(1.0), v!(1.004)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(0)); // equal at 2 digits
        let ret = call(&recs, "compare", &[v!(1.0), v!(1.1)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(-1));
        let ret = call(&recs, "is_zero", &[v!(0.001)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(true));
        let ret = call(&recs, "is_zero", &[v!(0.1)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(false));
    }

    #[tokio::test]
    async fn test_compute_quantity_converts_through_the_factors() {
        let env = test_env();
        // self: g (factor 1.0), to_unit: kg (factor 1000.0)
        let self_recs = uom_recs(&env, &[1]);
        seed(&env, &self_recs, "factor", v!(1.0)).await;
        let kg = uom_recs(&env, &[2]);
        seed(&env, &kg, "factor", v!(1000.0)).await;
        let ret = call(&self_recs, "_compute_quantity", &[v!(5000.0), v!(2)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(5.0));
        // no rounding when asked (5000 g -> 5.005 kg stays 5.005)
        seed(&env, &kg, "factor", v!(999.0)).await;
        let ret = call(&self_recs, "_compute_quantity", &[v!(5000.0), v!(2), v!(false)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(5000.0 / 999.0));
        // self == to_unit: the quantity is returned unchanged
        let ret = call(&self_recs, "_compute_quantity", &[v!(7.5), v!(1)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(7.5));
        // no to_unit: no division, no rounding
        let ret = call(&self_recs, "_compute_quantity", &[v!(7.5), null]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(7.5));
        // falsy qty or empty self: returned as given
        let ret = call(&self_recs, "_compute_quantity", &[null, v!(2)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert!(value.is_null());
        let empty = env.model("uom.uom");
        let ret = call(&empty, "_compute_quantity", &[v!(7.5), v!(2)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(7.5));
    }

    #[tokio::test]
    async fn test_check_qty_rounds_to_a_packaging_multiple() {
        let env = test_env();
        let self_recs = uom_recs(&env, &[1]);
        seed(&env, &self_recs, "factor", v!(1.0)).await;
        let packaging = uom_recs(&env, &[2]);
        // a packaging of 2 in the units of self (factor 0.5): the packaging
        // quantity 1 * 1 / 0.5 = 2.0 is exact at the 2-digit 'Product Unit'
        // precision of the fixture
        seed(&env, &packaging, "factor", v!(0.5)).await;
        // 9 units with a packaging of 2: rounds DOWN to 8, UP to 10
        let ret = call(&self_recs, "_check_qty", &[v!(9.0), v!(2), v!("DOWN")]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(8.0));
        let ret = call(&self_recs, "_check_qty", &[v!(9.0), v!(2), v!("UP")]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(10.0));
        // self == uom_id: the quantity is returned as is
        let ret = call(&self_recs, "_check_qty", &[v!(9.0), v!(1)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(9.0));
    }

    #[tokio::test]
    async fn test_compute_price() {
        let env = test_env();
        let self_recs = uom_recs(&env, &[1]);
        seed(&env, &self_recs, "factor", v!(1.0)).await;
        let kg = uom_recs(&env, &[2]);
        seed(&env, &kg, "factor", v!(1000.0)).await;
        // `amount = price * to_unit.factor / self.factor`
        let ret = call(&self_recs, "_compute_price", &[v!(10.0), v!(2)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(10000.0));
        // self == to_unit, no price, no to_unit: returned as given
        let ret = call(&self_recs, "_compute_price", &[v!(10.0), v!(1)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(10.0));
        let ret = call(&self_recs, "_compute_price", &[null, v!(2)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert!(value.is_null());
    }

    #[tokio::test]
    async fn test_filter_protected_uoms_on_the_null_cursor() {
        // the ir.model.data search finds nothing: no protected uom
        let env = test_env();
        let recs = uom_recs(&env, &[1, 2]);
        let ret = call(&recs, "_filter_protected_uoms", &[]).await.unwrap();
        let Ret::Records(protected) = ret else { panic!("expected a recordset") };
        assert!(protected.is_empty());
        assert_eq!(protected.model_name(), "uom.uom");
    }

    #[tokio::test]
    async fn test_onchange_critical_fields_passes_without_protected_uoms() {
        let env = test_env();
        let recs = uom_recs(&env, &[1]);
        let ret = call(&recs, "_onchange_critical_fields", &[]).await.unwrap();
        assert!(matches!(ret, Ret::None));
    }

    #[tokio::test]
    async fn test_has_common_reference_compares_the_parent_paths() {
        let env = test_env();
        let a = uom_recs(&env, &[1]);
        seed(&env, &a, "parent_path", v!("1/2/")).await;
        let b = uom_recs(&env, &[2]);
        seed(&env, &b, "parent_path", v!("1/2/3/")).await;
        let c = uom_recs(&env, &[3]);
        // a different root: no common reference unit
        seed(&env, &c, "parent_path", v!("5/3/")).await;
        let ret = call(&a, "_has_common_reference", &[v!(2)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(true));
        let ret = call(&a, "_has_common_reference", &[v!(3)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(false));
    }

    #[tokio::test]
    async fn test_compute_display_name_with_the_formatted_context() {
        let env = test_env();
        let recs = uom_recs(&env, &[1]);
        seed(&env, &recs, "name", v!("g")).await;
        seed(&env, &recs, "relative_factor", v!(1000.0)).await;
        let kg = uom_recs(&env, &[2]);
        seed(&env, &kg, "name", v!("kg")).await;
        seed(&env, &recs, "relative_uom_id", v!(2)).await;
        // with `formatted_display_name`: `g	--1000.0 kg--`
        let formatted = recs.with_context(vals! {"formatted_display_name": v!(true)});
        call(&formatted, "_compute_display_name", &[]).await.unwrap();
        let value = formatted.get("display_name").await.unwrap();
        assert_eq!(value.as_str(), Some("g\t--1000.0 kg--"));
    }

    #[test]
    fn test_rounding_method_literals() {
        assert!(matches!(rounding_method_from_str("HALF-UP").unwrap(), RoundingMethod::HalfUp));
        assert!(matches!(rounding_method_from_str("UP").unwrap(), RoundingMethod::Up));
        assert!(matches!(rounding_method_from_str("DOWN").unwrap(), RoundingMethod::Down));
        assert!(matches!(rounding_method_from_str("HALF-DOWN").unwrap(), RoundingMethod::HalfDown));
        assert!(matches!(rounding_method_from_str("HALF-EVEN").unwrap(), RoundingMethod::HalfEven));
        assert!(rounding_method_from_str("CEILING").is_err());
    }
}
