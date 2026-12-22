//! The taxes computation engine of `account_tax.py` — the Python mirror of
//! `account_tax.js` (lines 713-1392): the `_eval_taxes_computation_*` product
//! helpers, `_flatten_taxes_and_sort_them`, `_is_price_included`,
//! `_batch_for_taxes_computation`, `_propagate_extra_taxes_base`,
//! the `_eval_tax_amount_*` helpers, `_get_tax_details` and
//! `_adapt_price_unit_to_another_taxes`.
//!
//! The engine works on Rust-side structures (`TaxesData`, `BatchingResults`,
//! `TaxDetails`); the registered methods convert at the dynamic-call boundary,
//! where recordsets travel as ids (contract §14).

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::prelude::*;

use odoo_tools::float_utils::{float_round, RoundingMethod};

// ---------------------------------------------------------------------------
// The internal shapes of the computation
// ---------------------------------------------------------------------------

/// `evaluation_context` (account_tax.py:1239): the values every
/// `_eval_tax_amount_*` helper reads. `product` / `uom` / `special_mode` /
/// `document_tax_mode` are carried like the Python dict but only read by the
/// custom-formula machinery, which no ported code reaches yet.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct EvaluationContext {
    pub product: Value,
    pub uom: Value,
    pub price_unit: f64,
    pub quantity: f64,
    pub raw_base: f64,
    pub special_mode: Value,
    pub document_tax_mode: Value,
}

/// One entry of `taxes_data` (account_tax.py:1179): the values the engine
/// computes per tax. `tax_amount` / `base` / `taxes` being absent is
/// significant (Python: the key is not in the dict yet). `group` is re-read
/// from the batching results for the return value; `document_tax_mode` is
/// carried like the Python dict but only read by the custom-formula machinery.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct TaxExtraData {
    pub tax: Records,
    pub group: Option<Records>,
    pub batch: Records,
    pub price_include: bool,
    pub original_price_include: bool,
    pub document_tax_mode: Value,
    pub extra_base_for_tax: f64,
    pub extra_base_for_base: f64,
    pub tax_amount: Option<f64>,
    pub base: Option<f64>,
    pub taxes: Option<Records>,
    pub is_reverse_charge: bool,
}

/// The `taxes_data` dict, keyed by the id of `tax` (account_tax.py:1221).
#[derive(Clone, Debug, Default)]
pub(crate) struct TaxesData(Vec<TaxExtraData>);

impl TaxesData {
    pub fn new() -> TaxesData {
        TaxesData(Vec::new())
    }

    pub fn push(&mut self, data: TaxExtraData) {
        self.0.push(data);
    }

    pub fn iter(&self) -> impl Iterator<Item = &TaxExtraData> {
        self.0.iter()
    }

    fn index_of(&self, id: &Id) -> OdooResult<usize> {
        self.0
            .iter()
            .position(|data| data.tax.ids().first() == Some(id))
            .ok_or_else(|| OdooError::internal(format!("KeyError: taxes_data[{}]", id_debug(id))))
    }

    pub fn get(&self, id: &Id) -> OdooResult<&TaxExtraData> {
        let index = self.index_of(id)?;
        Ok(&self.0[index])
    }

    pub fn get_mut(&mut self, id: &Id) -> OdooResult<&mut TaxExtraData> {
        let index = self.index_of(id)?;
        Ok(&mut self.0[index])
    }
}

/// `id_ or repr(id_)` for the KeyError messages (Python renders the id).
fn id_debug(id: &Id) -> String {
    match id {
        Id::Db(id) => id.to_string(),
        Id::New(new_id) => new_id.py_str(),
    }
}

/// The result of `_batch_for_taxes_computation` (account_tax.py:948):
/// `batch_per_tax` maps each tax to its batch, `group_per_tax` each tax
/// retrieved from a group of taxes to its parent, `sorted_taxes` is the
/// evaluation order.
#[derive(Clone, Debug)]
pub(crate) struct BatchingResults {
    pub batch_per_tax: Vec<(Id, Records)>,
    pub group_per_tax: Vec<(Id, Records)>,
    pub sorted_taxes: Records,
}

impl BatchingResults {
    fn batch_of(&self, id: &Id) -> OdooResult<&Records> {
        self.batch_per_tax
            .iter()
            .find(|(tax_id, _)| tax_id == id)
            .map(|(_, batch)| batch)
            .ok_or_else(|| OdooError::internal(format!("KeyError: batch_per_tax[{}]", id_debug(id))))
    }

    fn group_of(&self, id: &Id) -> Option<&Records> {
        self.group_per_tax
            .iter()
            .find(|(tax_id, _)| tax_id == id)
            .map(|(_, group)| group)
    }
}

/// The result of `_get_tax_details` (account_tax.py:1320), with the recordsets
/// the Python dict carries.
#[derive(Clone, Debug)]
pub(crate) struct TaxDetailsEntry {
    pub tax: Records,
    pub taxes: Records,
    pub group: Records,
    pub batch: Records,
    pub tax_amount: f64,
    pub price_include: bool,
    pub original_price_include: bool,
    pub base_amount: f64,
    pub is_reverse_charge: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct TaxDetails {
    pub total_excluded: f64,
    pub total_included: f64,
    pub taxes_data: Vec<TaxDetailsEntry>,
}

/// `special_mode in (False, '<mode>')` (account_tax.py:1025 and elsewhere):
/// `None` is *not* in the tuple — Python compares with `==`, and the port
/// keeps the distinction between `None` and `False`.
fn mode_is(mode: &Value, other: &str) -> bool {
    mode.as_str() == Some(other)
}

fn mode_in(mode: &Value, other: &str) -> bool {
    mode.py_eq(&Value::Bool(false)) || mode.as_str() == Some(other)
}

// ---------------------------------------------------------------------------
// Product / uom helpers of the evaluation context ([!] Only added python-side)
// ---------------------------------------------------------------------------

method! {
    /// `_eval_taxes_computation_prepare_product_fields()` (account_tax.py:713):
    /// the fields to create the evaluation context from the product for the
    /// taxes computation.
    ///
    /// This method is not there in the javascript code. Anybody wanted to use
    /// the product during the taxes computation js-side needs to preload the
    /// product fields using this method.
    pub async fn _eval_taxes_computation_prepare_product_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let p = Params::new(args, kwargs);
        p.done()?;
        // return set()
        Ok(Ret::Value(Value::Array(Vec::new())))
    }
}

method! {
    /// `_eval_taxes_computation_prepare_product_default_values(field_names)`
    /// — `@api.model` (account_tax.py:726): the default values to be
    /// considered if there is no product at all.
    pub async fn _eval_taxes_computation_prepare_product_default_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_names: Value = p.get("field_names", Value::Null)?;
        p.done()?;
        let product_fields_values = default_values_for_fields(recs, "product.product", &field_names).await?;
        Ok(Ret::Value(Value::Object(product_fields_values)))
    }
}

method! {
    /// `_eval_taxes_computation_prepare_product_values(default_product_values,
    /// product=None)` — `@api.model` (account_tax.py:756): convert the product
    /// passed as parameter to a dictionary to be passed to
    /// `_eval_taxes_computation_prepare_context`.
    pub async fn _eval_taxes_computation_prepare_product_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default_product_values: Value = p.get("default_product_values", Value::Null)?;
        let product: Value = p.get("product", Value::Null)?;
        p.done()?;
        let product_values = prepare_record_values(recs, "product.product", &default_product_values, &product).await?;
        Ok(Ret::Value(Value::Object(product_values)))
    }
}

method! {
    /// `_eval_taxes_computation_turn_to_product_values(product=None)`
    /// (account_tax.py:776): call
    /// `_eval_taxes_computation_prepare_product_fields`,
    /// `_eval_taxes_computation_prepare_product_default_values` and
    /// `_eval_taxes_computation_prepare_product_values` all at once.
    pub async fn _eval_taxes_computation_turn_to_product_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product: Value = p.get("product", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(turn_to_product_values(recs, &product).await?))
    }
}

/// The body of `_eval_taxes_computation_turn_to_product_values`; the engine
/// calls this Rust function directly (the Python calls the methods, which the
/// port resolves dynamically through `call`).
async fn turn_to_product_values(self_recs: &Records, product: &Value) -> OdooResult<Value> {
    let product_fields = super::call_value(
        self_recs
            .call("_eval_taxes_computation_prepare_product_fields", &[], &Object::new())
            .await?,
    );
    let default_product_values = super::call_value(
        self_recs
            .call(
                "_eval_taxes_computation_prepare_product_default_values",
                &[product_fields],
                &Object::new(),
            )
            .await?,
    );
    Ok(super::call_value(
        self_recs
            .call(
                "_eval_taxes_computation_prepare_product_values",
                &[],
                &vals! {"default_product_values": default_product_values, "product": product.clone()},
            )
            .await?,
    ))
}

method! {
    /// `_eval_taxes_computation_prepare_product_uom_fields()` (account_tax.py:795):
    /// the fields to create the evaluation context from the product uom.
    pub async fn _eval_taxes_computation_prepare_product_uom_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::Array(Vec::new())))
    }
}

method! {
    /// `_eval_taxes_computation_prepare_product_uom_default_values(field_names)`
    /// — `@api.model` (account_tax.py:808).
    pub async fn _eval_taxes_computation_prepare_product_uom_default_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_names: Value = p.get("field_names", Value::Null)?;
        p.done()?;
        let product_uom_fields_values = default_values_for_fields(recs, "uom.uom", &field_names).await?;
        Ok(Ret::Value(Value::Object(product_uom_fields_values)))
    }
}

method! {
    /// `_eval_taxes_computation_prepare_product_uom_values(default_product_uom_values,
    /// product_uom=None)` — `@api.model` (account_tax.py:838).
    pub async fn _eval_taxes_computation_prepare_product_uom_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default_product_uom_values: Value = p.get("default_product_uom_values", Value::Null)?;
        let product_uom: Value = p.get("product_uom", Value::Null)?;
        p.done()?;
        let product_uom_values = prepare_record_values(recs, "uom.uom", &default_product_uom_values, &product_uom).await?;
        Ok(Ret::Value(Value::Object(product_uom_values)))
    }
}

/// The body of `_eval_taxes_computation_turn_to_product_uom_values`; the
/// engine calls this Rust function directly (the Python calls the methods,
/// which the port resolves dynamically through `call`).
async fn turn_to_product_uom_values(self_recs: &Records, product_uom: &Value) -> OdooResult<Value> {
    let product_uom_fields = super::call_value(
        self_recs
            .call("_eval_taxes_computation_prepare_product_uom_fields", &[], &Object::new())
            .await?,
    );
    let default_product_uom_values = super::call_value(
        self_recs
            .call(
                "_eval_taxes_computation_prepare_product_uom_default_values",
                &[product_uom_fields],
                &Object::new(),
            )
            .await?,
    );
    Ok(super::call_value(
        self_recs
            .call(
                "_eval_taxes_computation_prepare_product_uom_values",
                &[],
                &vals! {"default_product_uom_values": default_product_uom_values, "product_uom": product_uom.clone()},
            )
            .await?,
    ))
}

method! {
    /// `_eval_taxes_computation_turn_to_product_uom_values(product_uom=None)`
    /// (account_tax.py:858).
    pub async fn _eval_taxes_computation_turn_to_product_uom_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_uom: Value = p.get("product_uom", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(turn_to_product_uom_values(recs, &product_uom).await?))
    }
}

/// The body of `default_value_map` + the loop of
/// `_eval_taxes_computation_prepare_product_default_values`
/// (account_tax.py:742-754): a mapping `<field_name> => {'type': ..., 'default_value': ...}`.
async fn default_values_for_fields(recs: &Records, model_name: &str, field_names: &Value) -> OdooResult<Object> {
    let default_value_map = |field_type: &str| -> OdooResult<Value> {
        match field_type {
            "integer" => Ok(v!(0)),
            "float" => Ok(v!(0.0)),
            "monetary" => Ok(v!(0.0)),
            other => Err(OdooError::internal(format!("KeyError: {other:?}"))),
        }
    };
    let mut values = Object::new();
    for field_name in field_names.as_slice().unwrap_or(&[]) {
        let field_name = field_name
            .as_str()
            .ok_or_else(|| OdooError::internal("field_names must be names"))?
            .to_string();
        // field = self.env[model]._fields[field_name]
        let model = recs.model(model_name);
        let field = model
            .class()
            .field(&field_name)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {model_name}._fields[{field_name:?}]")))?;
        let field_type = field.ty.python_name();
        values.insert(
            field_name,
            v!({"type": field_type, "default_value": default_value_map(field_type)?}),
        );
    }
    Ok(values)
}

/// The body of `_eval_taxes_computation_prepare_product_values` after the
/// `sudo()` (account_tax.py:770-774).
async fn prepare_record_values(recs: &Records, model_name: &str, default_values: &Value, record: &Value) -> OdooResult<Object> {
    // product = product and product.sudo()
    let product = if record.is_truthy() {
        recs.model(model_name).browse(super::ids_of_value(record))
    } else {
        recs.model(model_name).browse(())
    };
    let mut values = Object::new();
    let default_values = default_values
        .as_object()
        .ok_or_else(|| OdooError::internal("default_product_values must be a dict"))?;
    for (field_name, field_info) in default_values {
        // product and product[field_name] or field_info['default_value']
        let value = if !product.is_empty() {
            let field_value = product.get(field_name).await?;
            if field_value.is_truthy() {
                field_value
            } else {
                field_info.get("default_value").cloned().unwrap_or(Value::Null)
            }
        } else {
            field_info.get("default_value").cloned().unwrap_or(Value::Null)
        };
        values.insert(field_name.clone(), value);
    }
    Ok(values)
}

// ---------------------------------------------------------------------------
// TAXES COMPUTATION
// ---------------------------------------------------------------------------

/// The `sort_key` of `_flatten_taxes_and_sort_them` (account_tax.py:890):
/// `(tax.sequence, tax.id or None)`.
async fn sort_key_value(tax: Records) -> OdooResult<Value> {
    let id = match tax.id()? {
        Id::Db(id) => Value::Int(id),
        // `tax.id or None`: an unsaved id is falsy, `None` when it carries no
        // origin
        Id::New(new_id) => new_id.origin().map(Value::Int).unwrap_or(Value::Null),
    };
    Ok(Value::Tuple(vec![tax.get("sequence").await?, id]))
}

/// `_flatten_taxes_and_sort_them(self)` (account_tax.py:877): flatten the
/// taxes, children at the bottom of the hierarchy, ordered by sequence.
pub(crate) async fn flatten_taxes_and_sort_them(self_recs: &Records) -> OdooResult<(Records, Vec<(Id, Records)>)> {
    let mut group_per_tax: Vec<(Id, Records)> = Vec::new();
    let mut sorted_taxes = self_recs.browse(());
    for tax in self_recs.sorted_by(sort_key_value, false).await?.iter() {
        if tax.get("amount_type").await? == v!("group") {
            let children = tax.recs("children_tax_ids").await?;
            let children = children.sorted_by(sort_key_value, false).await?;
            sorted_taxes = sorted_taxes.union_one(&children)?;
            for child in children.iter() {
                group_per_tax.push((child.id()?, tax.clone()));
            }
        } else {
            sorted_taxes = sorted_taxes.union_one(&tax)?;
        }
    }
    Ok((sorted_taxes, group_per_tax))
}

method! {
    /// `_flatten_taxes_and_sort_them()` (account_tax.py:877), the registered
    /// form: a `(sorted_taxes_ids, {child_id: parent_id})` pair — a recordset
    /// cannot travel through a dynamic call (contract §14).
    pub async fn _flatten_taxes_and_sort_them(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let (sorted_taxes, group_per_tax) = flatten_taxes_and_sort_them(recs).await?;
        let mut group_map = Object::new();
        for (child_id, group) in &group_per_tax {
            group_map.insert(id_debug(child_id), super::single_id_value(group));
        }
        Ok(Ret::Value(Value::Tuple(vec![
            super::ids_value_list(&sorted_taxes),
            Value::Object(group_map),
        ])))
    }
}

/// `_is_price_included(document_tax_mode=None, special_mode=False)`
/// (account_tax.py:905): get the price_include value of the tax, taking into
/// account the document_tax_mode.
pub(crate) async fn is_price_included(self_recs: &Records, document_tax_mode: &Value, special_mode: &Value) -> OdooResult<bool> {
    self_recs.ensure_one()?;
    if self_recs.get("has_negative_factor").await?.is_truthy() {
        return Ok(false);
    }
    if mode_is(special_mode, "total_included") {
        return Ok(true);
    }
    if mode_is(special_mode, "total_excluded") {
        return Ok(false);
    }
    let price_include_override = self_recs.get("price_include_override").await?;
    if price_include_override.is_truthy() {
        return Ok(price_include_override == v!("tax_included"));
    }
    if document_tax_mode.is_truthy() {
        return Ok(mode_is(document_tax_mode, "tax_included"));
    }
    Ok(self_recs.get("price_include").await?.is_truthy())
}

method! {
    /// `_is_price_included(document_tax_mode=None, special_mode=False)`
    /// (account_tax.py:905), the registered form.
    pub async fn _is_price_included(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let document_tax_mode: Value = p.get("document_tax_mode", Value::Null)?;
        let special_mode: Value = p.get("special_mode", Value::Bool(false))?;
        p.done()?;
        Ok(Ret::Value(Value::from(is_price_included(recs, &document_tax_mode, &special_mode).await?)))
    }
}

/// `_batch_for_taxes_computation(special_mode=False, filter_tax_function=None,
/// document_tax_mode=None)` (account_tax.py:927): group the current taxes all
/// together like price-included percent taxes or division taxes.
pub(crate) async fn batch_for_taxes_computation(
    self_recs: &Records,
    special_mode: &Value,
    filter_tax_function: &Value,
    document_tax_mode: &Value,
) -> OdooResult<BatchingResults> {
    let (sorted_taxes, group_per_tax) = flatten_taxes_and_sort_them(self_recs).await?;
    if filter_tax_function.is_truthy() {
        // A Python callable cannot travel through the dynamic call boundary
        // between units; the engine callers of this port pass none.
        return Err(OdooError::internal(
            "filter_tax_function is a Python callable, not expressible through the dynamic call boundary (account_tax.py:945)",
        ));
    }

    // Group them per batch.
    let mut batch_per_tax: Vec<(Id, Records)> = Vec::new();
    let mut batch = self_recs.browse(());
    let mut is_base_affected = false;
    let reversed_ids: Vec<Id> = sorted_taxes.ids().iter().rev().cloned().collect();
    for id in reversed_ids {
        let tax = sorted_taxes.browse([id]);
        if !batch.is_empty() {
            let first = batch.iter().next().expect("batch is not empty");
            let amount_type = tax.get("amount_type").await?;
            let first_amount_type = first.get("amount_type").await?;
            let include_base_amount = tax.get("include_base_amount").await?.is_truthy();
            let first_include_base_amount = first.get("include_base_amount").await?.is_truthy();
            let same_batch = amount_type == first_amount_type
                && (special_mode.is_truthy()
                    || is_price_included(&tax, document_tax_mode, &Value::Bool(false)).await?
                        == is_price_included(&first, document_tax_mode, &Value::Bool(false)).await?)
                && include_base_amount == first_include_base_amount
                && ((include_base_amount && !is_base_affected) || !include_base_amount);
            if !same_batch {
                for batch_tax in batch.iter() {
                    batch_per_tax.push((batch_tax.id()?, batch.clone()));
                }
                batch = self_recs.browse(());
            }
        }
        is_base_affected = tax.get("is_base_affected").await?.is_truthy();
        batch = batch.union_one(&tax)?;
    }
    if !batch.is_empty() {
        for batch_tax in batch.iter() {
            batch_per_tax.push((batch_tax.id()?, batch.clone()));
        }
    }
    Ok(BatchingResults { batch_per_tax, group_per_tax, sorted_taxes })
}

method! {
    /// `_batch_for_taxes_computation(...)` (account_tax.py:927), the
    /// registered form: recordsets travel as ids (contract §14), so
    /// `batch_per_tax` is `{tax_id: [batch_ids]}`, `group_per_tax` is
    /// `{tax_id: parent_id}` and `sorted_taxes` is `[ids]`.
    pub async fn _batch_for_taxes_computation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let special_mode: Value = p.get("special_mode", Value::Bool(false))?;
        let filter_tax_function: Value = p.get("filter_tax_function", Value::Null)?;
        let document_tax_mode: Value = p.get("document_tax_mode", Value::Null)?;
        p.done()?;
        let results = batch_for_taxes_computation(recs, &special_mode, &filter_tax_function, &document_tax_mode).await?;
        let mut batch_per_tax = Object::new();
        for (id, batch) in &results.batch_per_tax {
            batch_per_tax.insert(id_debug(id), super::rec_ids_value(batch)?);
        }
        let mut group_per_tax = Object::new();
        for (id, group) in &results.group_per_tax {
            group_per_tax.insert(id_debug(id), super::single_id_value(group));
        }
        Ok(Ret::Value(Value::Object(vals! {
            "batch_per_tax": Value::Object(batch_per_tax),
            "group_per_tax": Value::Object(group_per_tax),
            "sorted_taxes": super::ids_value_list(&results.sorted_taxes),
        })))
    }
}

/// `_propagate_extra_taxes_base(tax, taxes_data, special_mode=False)`
/// (account_tax.py:981): add which tax needs to be added as an 'extra_base' to
/// the others.
pub(crate) async fn propagate_extra_taxes_base(
    self_recs: &Records,
    tax: &Records,
    taxes_data: &mut TaxesData,
    special_mode: &Value,
) -> OdooResult<()> {
    let tax_id = tax.id()?;
    let tax_data = taxes_data.get(&tax_id)?;
    let original_price_include = tax_data.original_price_include;
    let include_base_amount = tax.get("include_base_amount").await?.is_truthy();
    let batch_ids: Vec<Id> = tax_data.batch.ids().to_vec();
    let tax_amount = tax_data
        .tax_amount
        .ok_or_else(|| OdooError::internal("KeyError: 'tax_amount'"))?;

    let in_batch = |rec: &Records| matches!(rec.ids(), [single] if batch_ids.contains(single));
    let mut tax_before: Vec<Records> = Vec::new();
    for other in self_recs.iter() {
        if in_batch(&other) {
            break;
        }
        tax_before.push(other);
    }
    let mut tax_after: Vec<Records> = Vec::new();
    for id in self_recs.ids().iter().rev() {
        let other = self_recs.browse([id.clone()]);
        if in_batch(&other) {
            break;
        }
        tax_after.push(other);
    }
    let add_extra_base = |taxes_data: &mut TaxesData, other_tax: &Records, sign: f64| -> OdooResult<()> {
        let other_id = other_tax.id()?;
        let other = taxes_data.get_mut(&other_id)?;
        if other.tax_amount.is_none() {
            other.extra_base_for_tax += sign * tax_amount;
        }
        other.extra_base_for_base += sign * tax_amount;
        Ok(())
    };

    if original_price_include {
        // Suppose:
        // 1.
        // t1: price-excluded fixed tax of 1, include_base_amount
        // t2: price-included 10% tax
        // On a price unit of 120, t1 is computed first since the tax amount affects the price unit.
        // Then, t2 can be computed on 120 + 1 = 121.
        // However, since t1 is not price-included, its base amount is computed by removing first the tax amount of t2.
        // 2.
        // t1: price-included fixed tax of 1
        // t2: price-included 10% tax
        // On a price unit of 122, base amount of t2 is computed as 122 - 1 = 121
        if mode_in(special_mode, "total_included") {
            if include_base_amount {
                for other_tax in &tax_after {
                    if !other_tax.get("is_base_affected").await?.is_truthy() {
                        add_extra_base(taxes_data, other_tax, -1.0)?;
                    }
                }
            } else {
                for other_tax in &tax_after {
                    add_extra_base(taxes_data, other_tax, -1.0)?;
                }
            }
            for other_tax in &tax_before {
                add_extra_base(taxes_data, other_tax, -1.0)?;
            }
        }
        // Suppose:
        // 1.
        // t1: price-included 10% tax
        // t2: price-excluded 10% tax
        // If the price unit is 121, the base amount of t1 is computed as 121 / 1.1 = 110
        // With special_mode = 'total_excluded', 110 is provided as price unit.
        // To compute the base amount of t2, we need to add back the tax amount of t1.
        // 2.
        // t1: price-included fixed tax of 1, include_base_amount
        // t2: price-included 10% tax
        // On a price unit of 121, with t1 being include_base_amount, the base amount of t2 is 121
        // With special_mode = 'total_excluded' 109 is provided as price unit.
        // To compute the base amount of t2, we need to add the tax amount of t1 first
        else {
            // special_mode == 'total_excluded'
            if include_base_amount {
                for other_tax in &tax_after {
                    if other_tax.get("is_base_affected").await?.is_truthy() {
                        add_extra_base(taxes_data, other_tax, 1.0)?;
                    }
                }
            }
        }
    } else {
        // Case of a tax affecting the base of the subsequent ones, no price included taxes.
        if mode_in(special_mode, "total_excluded") {
            if include_base_amount {
                for other_tax in &tax_after {
                    if other_tax.get("is_base_affected").await?.is_truthy() {
                        add_extra_base(taxes_data, other_tax, 1.0)?;
                    }
                }
            }
        }
        // Suppose:
        // 1.
        // t1: price-excluded 10% tax, include base amount
        // t2: price-excluded 10% tax
        // On a price unit of 100,
        // The tax of t1 is 100 * 1.1 = 110.
        // The tax of t2 is 110 * 1.1 = 121.
        // With special_mode = 'total_included', 121 is provided as price unit.
        // The tax amount of t2 is computed like a price-included tax: 121 / 1.1 = 110.
        // Since t1 is 'include base amount', t2 has already been subtracted from the price unit.
        // 2.
        // t1: price-excluded fixed tax of 1
        // t2: price-excluded 10% tax
        // On a price unit of 110, the tax of t2 is 110 * 1.1 = 121
        // With special_mode = 'total_included', 122 is provided as price unit.
        // The base amount of t2 should be computed by removing the tax amount of t1 first
        else {
            // special_mode == 'total_included'
            if !include_base_amount {
                for other_tax in &tax_after {
                    add_extra_base(taxes_data, other_tax, -1.0)?;
                }
            }
            for other_tax in &tax_before {
                add_extra_base(taxes_data, other_tax, -1.0)?;
            }
        }
    }
    Ok(())
}

method! {
    /// `_propagate_extra_taxes_base(tax, taxes_data, special_mode=False)`
    /// (account_tax.py:981), the registered form: `taxes_data` travels as
    /// `{tax_id: {'batch': [ids], 'tax_amount': ..., 'extra_base_for_tax': ...,
    /// 'extra_base_for_base': ..., 'original_price_include': ...}}` and the
    /// updated mapping is *returned* (the Python mutates the dict in place).
    pub async fn _propagate_extra_taxes_base(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tax_value: Value = p.get("tax", Value::Null)?;
        let taxes_data_value: Value = p.get("taxes_data", Value::Null)?;
        let special_mode: Value = p.get("special_mode", Value::Bool(false))?;
        p.done()?;
        let tax = recs.browse(super::ids_of_value(&tax_value));
        let mut taxes_data = taxes_data_from_value(recs, &taxes_data_value)?;
        propagate_extra_taxes_base(recs, &tax, &mut taxes_data, &special_mode).await?;
        Ok(Ret::Value(taxes_data_to_value(&taxes_data)?))
    }
}

/// The `taxes_data` dict of the registered form (see
/// [`_propagate_extra_taxes_base`]) rebuilt as [`TaxesData`].
fn taxes_data_from_value(recs: &Records, value: &Value) -> OdooResult<TaxesData> {
    let mut taxes_data = TaxesData::new();
    let Some(entries) = value.as_object() else {
        return Err(OdooError::internal("taxes_data must be a dict"));
    };
    for (tax_id, data) in entries {
        let id = Id::from_value(&Value::from(tax_id.parse::<i64>().map_err(|_| {
            OdooError::internal(format!("taxes_data: invalid tax id {tax_id:?}"))
        })?))?;
        let tax = recs.browse([id.clone()]);
        let batch_ids = data.get("batch").cloned().unwrap_or(Value::Bool(false));
        taxes_data.push(TaxExtraData {
            tax,
            group: None,
            batch: recs.browse(super::ids_of_value(&batch_ids)),
            price_include: false,
            original_price_include: data.get("original_price_include").map(Value::is_truthy).unwrap_or(false),
            document_tax_mode: Value::Bool(false),
            extra_base_for_tax: data.get("extra_base_for_tax").and_then(Value::as_f64).unwrap_or(0.0),
            extra_base_for_base: data.get("extra_base_for_base").and_then(Value::as_f64).unwrap_or(0.0),
            tax_amount: data.get("tax_amount").and_then(Value::as_f64),
            base: data.get("base").and_then(Value::as_f64),
            taxes: None,
            is_reverse_charge: false,
        });
    }
    Ok(taxes_data)
}

/// [`TaxesData`] back to the registered form.
fn taxes_data_to_value(taxes_data: &TaxesData) -> OdooResult<Value> {
    let mut entries = Object::new();
    for data in taxes_data.iter() {
        let mut entry = Object::new();
        entry.insert("batch".to_string(), super::rec_ids_value(&data.batch)?);
        if let Some(amount) = data.tax_amount {
            entry.insert("tax_amount".to_string(), Value::from(amount));
        }
        if let Some(base) = data.base {
            entry.insert("base".to_string(), Value::from(base));
        }
        entry.insert("extra_base_for_tax".to_string(), Value::from(data.extra_base_for_tax));
        entry.insert("extra_base_for_base".to_string(), Value::from(data.extra_base_for_base));
        entry.insert("original_price_include".to_string(), Value::from(data.original_price_include));
        entries.insert(id_debug(&data.tax.id()?), Value::Object(entry));
    }
    Ok(Value::Object(entries))
}

// ---------------------------------------------------------------------------
// The per-tax amount evaluators
// ---------------------------------------------------------------------------

/// Which `_eval_tax_amount_*` helper `eval_tax_amount` runs (the Python passes
/// the bound method as a value).
#[derive(Clone, Copy, Debug)]
enum TaxAmountFunction {
    Fixed,
    PriceIncluded,
    PriceExcluded,
}

/// `_eval_tax_amount_fixed_amount(batch, raw_base, evaluation_context)`
/// (account_tax.py:1087): eval the tax amount for a single tax during the
/// first ascending order for fixed taxes. `None` means "evaluated later".
async fn eval_tax_amount_fixed_amount(
    tax: &Records,
    batch: &Records,
    raw_base: f64,
    evaluation_context: &EvaluationContext,
) -> OdooResult<Option<f64>> {
    let _ = (batch, raw_base);
    if tax.get("amount_type").await? == v!("fixed") {
        let sign = if evaluation_context.price_unit < 0.0 { -1.0 } else { 1.0 };
        let amount = tax.get("amount").await?.to_f64().unwrap_or(0.0);
        return Ok(Some(sign * evaluation_context.quantity * amount));
    }
    Ok(None)
}

/// `_eval_tax_amount_price_included(batch, raw_base, evaluation_context)`
/// (account_tax.py:1102): eval the tax amount for a single tax during the
/// descending order for price-included taxes.
async fn eval_tax_amount_price_included(
    tax: &Records,
    batch: &Records,
    raw_base: f64,
    _evaluation_context: &EvaluationContext,
) -> OdooResult<Option<f64>> {
    tax.ensure_one()?;
    let amount = tax.get("amount").await?.to_f64().unwrap_or(0.0);
    if tax.get("amount_type").await? == v!("percent") {
        let mut total_amount = 0.0;
        for batch_tax in batch.iter() {
            total_amount += batch_tax.get("amount").await?.to_f64().unwrap_or(0.0);
        }
        let total_percentage = total_amount / 100.0;
        let to_price_excluded_factor = if total_percentage != -1.0 { 1.0 / (1.0 + total_percentage) } else { 0.0 };
        return Ok(Some(raw_base * to_price_excluded_factor * amount / 100.0));
    }
    if tax.get("amount_type").await? == v!("division") {
        return Ok(Some(raw_base * amount / 100.0));
    }
    Ok(None)
}

/// `_eval_tax_amount_price_excluded(batch, raw_base, evaluation_context)`
/// (account_tax.py:1122): eval the tax amount for a single tax during the
/// second ascending order for price-excluded taxes.
async fn eval_tax_amount_price_excluded(
    tax: &Records,
    batch: &Records,
    raw_base: f64,
    _evaluation_context: &EvaluationContext,
) -> OdooResult<Option<f64>> {
    tax.ensure_one()?;
    let amount = tax.get("amount").await?.to_f64().unwrap_or(0.0);
    if tax.get("amount_type").await? == v!("percent") {
        return Ok(Some(raw_base * amount / 100.0));
    }
    if tax.get("amount_type").await? == v!("division") {
        let mut total_amount = 0.0;
        for batch_tax in batch.iter() {
            total_amount += batch_tax.get("amount").await?.to_f64().unwrap_or(0.0);
        }
        let total_percentage = total_amount / 100.0;
        let incl_base_multiplicator = if total_percentage == 1.0 { 1.0 } else { 1.0 - total_percentage };
        return Ok(Some(raw_base * amount / 100.0 / incl_base_multiplicator));
    }
    Ok(None)
}

/// The `add_tax_amount_to_results` closure of `_get_tax_details`
/// (account_tax.py:1186).
#[allow(clippy::too_many_arguments)]
async fn add_tax_amount_to_results(
    tax: &Records,
    tax_amount: f64,
    taxes_data: &mut TaxesData,
    reverse_charge_taxes_data: &mut TaxesData,
    sorted_taxes: &Records,
    rounding_method: &str,
    precision_rounding: f64,
    special_mode: &Value,
) -> OdooResult<()> {
    let mut amount = tax_amount;
    if rounding_method == "round_per_line" {
        amount = float_round(amount, None, Some(precision_rounding), RoundingMethod::HalfUp)?;
    }
    taxes_data.get_mut(&tax.id()?)?.tax_amount = Some(amount);
    if tax.get("has_negative_factor").await?.is_truthy() {
        reverse_charge_taxes_data.get_mut(&tax.id()?)?.tax_amount = Some(-amount);
    }
    propagate_extra_taxes_base(sorted_taxes, tax, taxes_data, special_mode).await
}

/// The `eval_tax_amount` closure of `_get_tax_details` (account_tax.py:1194).
#[allow(clippy::too_many_arguments)]
async fn eval_tax_amount(
    tax_amount_function: TaxAmountFunction,
    tax: &Records,
    taxes_data: &mut TaxesData,
    reverse_charge_taxes_data: &mut TaxesData,
    sorted_taxes: &Records,
    rounding_method: &str,
    precision_rounding: f64,
    special_mode: &Value,
    evaluation_context: &EvaluationContext,
) -> OdooResult<()> {
    let tax_id = tax.id()?;
    // is_already_computed = 'tax_amount' in taxes_data[tax.id]
    if taxes_data.get(&tax_id)?.tax_amount.is_some() {
        return Ok(());
    }
    let batch_ids: Vec<Id> = taxes_data.get(&tax_id)?.batch.ids().to_vec();
    let extra_base_for_tax = taxes_data.get(&tax_id)?.extra_base_for_tax;
    let batch = tax.browse(batch_ids);
    let raw_base = evaluation_context.raw_base + extra_base_for_tax;
    let tax_amount = match tax_amount_function {
        TaxAmountFunction::Fixed => eval_tax_amount_fixed_amount(tax, &batch, raw_base, evaluation_context).await?,
        TaxAmountFunction::PriceIncluded => {
            eval_tax_amount_price_included(tax, &batch, raw_base, evaluation_context).await?
        }
        TaxAmountFunction::PriceExcluded => {
            eval_tax_amount_price_excluded(tax, &batch, raw_base, evaluation_context).await?
        }
    };
    if let Some(tax_amount) = tax_amount {
        add_tax_amount_to_results(
            tax,
            tax_amount,
            taxes_data,
            reverse_charge_taxes_data,
            sorted_taxes,
            rounding_method,
            precision_rounding,
            special_mode,
        )
        .await?;
    }
    Ok(())
}

method! {
    /// `_eval_tax_amount_fixed_amount(batch, raw_base, evaluation_context)`
    /// (account_tax.py:1087), the registered form: `batch` travels as ids.
    pub async fn _eval_tax_amount_fixed_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch: Value = p.get("batch", Value::Null)?;
        let raw_base: f64 = p.get("raw_base", 0.0)?;
        let evaluation_context: Value = p.get("evaluation_context", Value::Null)?;
        p.done()?;
        let batch = recs.browse(super::ids_of_value(&batch));
        let evaluation_context = evaluation_context_from_value(&evaluation_context)?;
        let amount = eval_tax_amount_fixed_amount(recs, &batch, raw_base, &evaluation_context).await?;
        Ok(Ret::Value(amount.map(Value::from).unwrap_or(Value::Null)))
    }
}

method! {
    /// `_eval_tax_amount_price_included(batch, raw_base, evaluation_context)`
    /// (account_tax.py:1102), the registered form.
    pub async fn _eval_tax_amount_price_included(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch: Value = p.get("batch", Value::Null)?;
        let raw_base: f64 = p.get("raw_base", 0.0)?;
        let evaluation_context: Value = p.get("evaluation_context", Value::Null)?;
        p.done()?;
        let batch = recs.browse(super::ids_of_value(&batch));
        let evaluation_context = evaluation_context_from_value(&evaluation_context)?;
        let amount = eval_tax_amount_price_included(recs, &batch, raw_base, &evaluation_context).await?;
        Ok(Ret::Value(amount.map(Value::from).unwrap_or(Value::Null)))
    }
}

method! {
    /// `_eval_tax_amount_price_excluded(batch, raw_base, evaluation_context)`
    /// (account_tax.py:1122), the registered form.
    pub async fn _eval_tax_amount_price_excluded(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch: Value = p.get("batch", Value::Null)?;
        let raw_base: f64 = p.get("raw_base", 0.0)?;
        let evaluation_context: Value = p.get("evaluation_context", Value::Null)?;
        p.done()?;
        let batch = recs.browse(super::ids_of_value(&batch));
        let evaluation_context = evaluation_context_from_value(&evaluation_context)?;
        let amount = eval_tax_amount_price_excluded(recs, &batch, raw_base, &evaluation_context).await?;
        Ok(Ret::Value(amount.map(Value::from).unwrap_or(Value::Null)))
    }
}

/// The `evaluation_context` dict of the registered forms rebuilt.
fn evaluation_context_from_value(value: &Value) -> OdooResult<EvaluationContext> {
    let context = value
        .as_object()
        .ok_or_else(|| OdooError::internal("evaluation_context must be a dict"))?;
    Ok(EvaluationContext {
        product: context.get("product").cloned().unwrap_or(Value::Null),
        uom: context.get("uom").cloned().unwrap_or(Value::Null),
        price_unit: context.get("price_unit").and_then(Value::as_f64).unwrap_or(0.0),
        quantity: context.get("quantity").and_then(Value::as_f64).unwrap_or(0.0),
        raw_base: context.get("raw_base").and_then(Value::as_f64).unwrap_or(0.0),
        special_mode: context.get("special_mode").cloned().unwrap_or(Value::Bool(false)),
        document_tax_mode: context.get("document_tax_mode").cloned().unwrap_or(Value::Null),
    })
}

// ---------------------------------------------------------------------------
// _get_tax_details
// ---------------------------------------------------------------------------

method! {
    /// `_get_tax_details(price_unit, quantity, precision_rounding=0.01,
    /// rounding_method='round_per_line', product=None, product_uom=None,
    /// special_mode=False, manual_tax_amounts=None, filter_tax_function=None,
    /// document_tax_mode=None)` (account_tax.py:1142): compute the tax/base
    /// amounts for the current taxes. Recordsets travel as ids (contract §14):
    /// `product` / `product_uom` are product ids, and the `taxes_data` entries
    /// carry `tax` / `taxes` / `group` / `batch` as ids.
    pub async fn _get_tax_details(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let price_unit: f64 = p.get("price_unit", 0.0)?;
        let quantity: f64 = p.get("quantity", 0.0)?;
        let precision_rounding: f64 = p.get("precision_rounding", 0.01)?;
        let rounding_method: String = p.get("rounding_method", "round_per_line".to_string())?;
        let product: Value = p.get("product", Value::Null)?;
        let product_uom: Value = p.get("product_uom", Value::Null)?;
        let special_mode: Value = p.get("special_mode", Value::Bool(false))?;
        let manual_tax_amounts: Value = p.get("manual_tax_amounts", Value::Null)?;
        let filter_tax_function: Value = p.get("filter_tax_function", Value::Null)?;
        let document_tax_mode: Value = p.get("document_tax_mode", Value::Null)?;
        p.done()?;
        let details = get_tax_details(
            recs,
            price_unit,
            quantity,
            precision_rounding,
            &rounding_method,
            &product,
            &product_uom,
            &special_mode,
            &manual_tax_amounts,
            &filter_tax_function,
            &document_tax_mode,
        )
        .await?;
        Ok(Ret::Value(tax_details_to_value(recs, &details)?))
    }
}

/// The body of `_get_tax_details` (account_tax.py:1142-1337).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn get_tax_details(
    self_recs: &Records,
    price_unit: f64,
    quantity: f64,
    precision_rounding: f64,
    rounding_method: &str,
    product: &Value,
    product_uom: &Value,
    special_mode: &Value,
    _manual_tax_amounts: &Value,
    filter_tax_function: &Value,
    document_tax_mode: &Value,
) -> OdooResult<TaxDetails> {
    // Flatten the taxes, order them and filter them if necessary.
    let batching_results = batch_for_taxes_computation(self_recs, special_mode, filter_tax_function, document_tax_mode).await?;
    let sorted_taxes = batching_results.sorted_taxes.clone();
    let mut taxes_data = TaxesData::new();
    let mut reverse_charge_taxes_data = TaxesData::new();
    for tax in sorted_taxes.iter() {
        let group = batching_results.group_of(&tax.id()?).cloned();
        let batch = batching_results.batch_of(&tax.id()?)?.clone();
        taxes_data.push(TaxExtraData {
            tax: tax.clone(),
            group,
            batch,
            price_include: is_price_included(&tax, document_tax_mode, special_mode).await?,
            original_price_include: is_price_included(&tax, document_tax_mode, &Value::Bool(false)).await?,
            document_tax_mode: document_tax_mode.clone(),
            extra_base_for_tax: 0.0,
            extra_base_for_base: 0.0,
            tax_amount: None,
            base: None,
            taxes: None,
            is_reverse_charge: false,
        });
        if tax.get("has_negative_factor").await?.is_truthy() {
            let mut reverse_charge_data = taxes_data.get(&tax.id()?)?.clone();
            reverse_charge_data.is_reverse_charge = true;
            reverse_charge_taxes_data.push(reverse_charge_data);
        }
    }

    let mut raw_base = quantity * price_unit;
    if rounding_method == "round_per_line" {
        raw_base = float_round(raw_base, None, Some(precision_rounding), RoundingMethod::HalfUp)?;
    }

    let evaluation_context = EvaluationContext {
        product: turn_to_product_values(&sorted_taxes, product).await?,
        uom: turn_to_product_uom_values(&sorted_taxes, product_uom).await?,
        price_unit,
        quantity,
        raw_base,
        special_mode: special_mode.clone(),
        document_tax_mode: document_tax_mode.clone(),
    };

    // Define the order in which the taxes must be evaluated.
    // Fixed taxes are computed directly because they could affect the base of a price included batch right after.
    // Suppose:
    // t1: fixed tax of 1, include base amount
    // t2: 21% price included tax
    // If the price unit is 121, the base amount of t1 is computed as 121 / 1.1 = 110
    // With special_mode = 'total_excluded', 110 is provided as price unit.
    // To compute the base amount of t2, we need to add back the tax amount of t1.
    for id in sorted_taxes.ids().iter().rev() {
        let tax = sorted_taxes.browse([id.clone()]);
        eval_tax_amount(
            TaxAmountFunction::Fixed,
            &tax,
            &mut taxes_data,
            &mut reverse_charge_taxes_data,
            &sorted_taxes,
            rounding_method,
            precision_rounding,
            special_mode,
            &evaluation_context,
        )
        .await?;
    }

    // Then, let's travel the batches in the reverse order and process the price-included taxes.
    for id in sorted_taxes.ids().iter().rev() {
        let tax = sorted_taxes.browse([id.clone()]);
        if taxes_data.get(id)?.price_include {
            eval_tax_amount(
                TaxAmountFunction::PriceIncluded,
                &tax,
                &mut taxes_data,
                &mut reverse_charge_taxes_data,
                &sorted_taxes,
                rounding_method,
                precision_rounding,
                special_mode,
                &evaluation_context,
            )
            .await?;
        }
    }

    // Then, let's travel the batches in the normal order and process the price-excluded taxes.
    for id in sorted_taxes.ids().iter() {
        let tax = sorted_taxes.browse([id.clone()]);
        if !taxes_data.get(id)?.price_include {
            eval_tax_amount(
                TaxAmountFunction::PriceExcluded,
                &tax,
                &mut taxes_data,
                &mut reverse_charge_taxes_data,
                &sorted_taxes,
                rounding_method,
                precision_rounding,
                special_mode,
                &evaluation_context,
            )
            .await?;
        }
    }

    // Mark the base to be computed in the descending order. The order doesn't matter for no special mode or 'total_excluded' but
    // it must be in the reverse order when special_mode is 'total_included'.
    let mut subsequent_taxes = self_recs.browse(());
    for id in sorted_taxes.ids().iter().rev() {
        let tax = sorted_taxes.browse([id.clone()]);
        if taxes_data.get(id)?.tax_amount.is_none() {
            continue;
        }

        // Base amount.
        let batch = taxes_data.get(id)?.batch.clone();
        let mut total_tax_amount = 0.0;
        for other_tax in batch.iter() {
            total_tax_amount += taxes_data
                .get(&other_tax.id()?)?
                .tax_amount
                .ok_or_else(|| OdooError::internal("KeyError: 'tax_amount'"))?;
        }
        for other_tax in batch.iter() {
            if other_tax.get("has_negative_factor").await?.is_truthy() {
                total_tax_amount += reverse_charge_taxes_data
                    .get(&other_tax.id()?)?
                    .tax_amount
                    .ok_or_else(|| OdooError::internal("KeyError: 'tax_amount'"))?;
            }
        }
        let extra_base_for_base = taxes_data.get(id)?.extra_base_for_base;
        let mut base = raw_base + extra_base_for_base;
        let price_include = taxes_data.get(id)?.price_include;
        if price_include && mode_in(special_mode, "total_included") {
            base -= total_tax_amount;
        }
        taxes_data.get_mut(id)?.base = Some(base);

        // Subsequent taxes.
        let mut taxes = self_recs.browse(());
        if tax.get("include_base_amount").await?.is_truthy() {
            taxes = taxes.union_one(&subsequent_taxes)?;
        }
        taxes_data.get_mut(id)?.taxes = Some(taxes);

        // Reverse charge.
        if tax.get("has_negative_factor").await?.is_truthy() {
            let taxes = taxes_data.get(id)?.taxes.clone().unwrap_or_else(|| self_recs.browse(()));
            let reverse_charge_data = reverse_charge_taxes_data.get_mut(id)?;
            reverse_charge_data.base = Some(base);
            reverse_charge_data.taxes = Some(taxes);
        }

        if tax.get("is_base_affected").await?.is_truthy() {
            subsequent_taxes = subsequent_taxes.union_one(&tax)?;
        }
    }

    let mut taxes_data_list: Vec<TaxExtraData> = Vec::new();
    for tax_data in taxes_data.iter() {
        if tax_data.tax_amount.is_some() {
            taxes_data_list.push(tax_data.clone());
            if tax_data.tax.get("has_negative_factor").await?.is_truthy() {
                taxes_data_list.push(reverse_charge_taxes_data.get(&tax_data.tax.id()?)?.clone());
            }
        }
    }

    let (total_excluded, total_included) = if !taxes_data_list.is_empty() {
        let total_excluded = taxes_data_list[0]
            .base
            .ok_or_else(|| OdooError::internal("KeyError: 'base'"))?;
        let mut tax_amount = 0.0;
        for tax_data in &taxes_data_list {
            tax_amount += tax_data
                .tax_amount
                .ok_or_else(|| OdooError::internal("KeyError: 'tax_amount'"))?;
        }
        (total_excluded, total_excluded + tax_amount)
    } else {
        (raw_base, raw_base)
    };

    let mut entries = Vec::new();
    for tax_data in &taxes_data_list {
        entries.push(TaxDetailsEntry {
            tax: tax_data.tax.clone(),
            taxes: tax_data.taxes.clone().unwrap_or_else(|| self_recs.browse(())),
            group: batching_results
                .group_of(&tax_data.tax.id()?)
                .cloned()
                .unwrap_or_else(|| self_recs.browse(())),
            batch: batching_results.batch_of(&tax_data.tax.id()?)?.clone(),
            tax_amount: tax_data
                .tax_amount
                .ok_or_else(|| OdooError::internal("KeyError: 'tax_amount'"))?,
            price_include: tax_data.price_include,
            original_price_include: tax_data.original_price_include,
            base_amount: tax_data.base.ok_or_else(|| OdooError::internal("KeyError: 'base'"))?,
            is_reverse_charge: tax_data.is_reverse_charge,
        });
    }
    Ok(TaxDetails { total_excluded, total_included, taxes_data: entries })
}

/// [`TaxDetails`] into the dict `_get_tax_details` returns, with the
/// recordsets as ids (contract §14).
fn tax_details_to_value(self_recs: &Records, details: &TaxDetails) -> OdooResult<Value> {
    let mut taxes_data = Vec::new();
    for entry in &details.taxes_data {
        taxes_data.push(vals! {
            "tax": super::rec_ids_value(&entry.tax)?,
            "taxes": super::rec_ids_value(&entry.taxes)?,
            "group": super::single_id_value(&entry.group),
            "batch": super::rec_ids_value(&entry.batch)?,
            "tax_amount": entry.tax_amount,
            "price_include": entry.price_include,
            "original_price_include": entry.original_price_include,
            "base_amount": entry.base_amount,
            "is_reverse_charge": entry.is_reverse_charge,
        });
    }
    let _ = self_recs;
    Ok(Value::Object(vals! {
        "total_excluded": details.total_excluded,
        "total_included": details.total_included,
        "taxes_data": Value::from_vec(taxes_data),
    }))
}

// ---------------------------------------------------------------------------
// MAPPING PRICE_UNIT
// ---------------------------------------------------------------------------

method! {
    /// `_adapt_price_unit_to_another_taxes(price_unit, product, original_taxes,
    /// new_taxes, product_uom=None, document_tax_mode=None)` — `@api.model`
    /// (account_tax.py:1343): from the price unit and taxes given as
    /// parameter, compute a new price unit corresponding to the new taxes.
    /// The taxes travel as ids (contract §14).
    pub async fn _adapt_price_unit_to_another_taxes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let price_unit: f64 = p.get("price_unit", 0.0)?;
        let product: Value = p.get("product", Value::Null)?;
        let original_taxes: Value = p.get("original_taxes", Value::Null)?;
        let new_taxes: Value = p.get("new_taxes", Value::Null)?;
        let product_uom: Value = p.get("product_uom", Value::Null)?;
        let document_tax_mode: Value = p.get("document_tax_mode", Value::Null)?;
        p.done()?;
        let tax_model = recs.model("account.tax");
        let original_taxes = tax_model.browse(super::ids_of_value(&original_taxes));
        let new_taxes = tax_model.browse(super::ids_of_value(&new_taxes));
        // if original_taxes == new_taxes or any(not tax._is_price_included(document_tax_mode) for tax in original_taxes):
        let mut some_price_excluded = false;
        for tax in original_taxes.iter() {
            if !is_price_included(&tax, &document_tax_mode, &Value::Bool(false)).await? {
                some_price_excluded = true;
                break;
            }
        }
        if original_taxes == new_taxes || some_price_excluded {
            return Ok(Ret::Value(Value::from(price_unit)));
        }

        // Find the price unit without tax.
        let taxes_computation = get_tax_details(
            &original_taxes,
            price_unit,
            1.0,
            0.01,
            "round_globally",
            &product,
            &product_uom,
            &Value::Bool(false),
            &Value::Null,
            &Value::Null,
            &document_tax_mode,
        )
        .await?;
        let price_unit = taxes_computation.total_excluded;

        // Find the new price unit after applying the price included taxes.
        let taxes_computation = get_tax_details(
            &new_taxes,
            price_unit,
            1.0,
            0.01,
            "round_globally",
            &product,
            &product_uom,
            &v!("total_excluded"),
            &Value::Null,
            &Value::Null,
            &Value::Bool(false),
        )
        .await?;
        let mut delta = 0.0;
        for entry in &taxes_computation.taxes_data {
            if is_price_included(&entry.tax, &document_tax_mode, &Value::Bool(false)).await? {
                delta += entry.tax_amount;
            }
        }
        Ok(Ret::Value(Value::from(price_unit + delta)))
    }
}
