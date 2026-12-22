//! The registered methods of `ir.fields.converter` (`IrFieldsConverter`),
//! each binding the parameters of its Python original through [`Params`] and
//! delegating to the free functions of [`super::converters`] and
//! [`super::records`].
//!
//! The converters take `(model, field, value, savepoint)`: ``model`` is the
//! model *name* over the dynamic convention (Python passes the recordset and
//! only reads `_name`), ``field`` a field name or a `{comodel_name, name}`
//! dict (the `FakeField`), and ``savepoint`` is unusable over a dynamic call
//! (the `Savepoint` handle of `load()` cannot cross it; see the status file).

use odoo::prelude::*;

use odoo_orm::method;
use odoo_orm::prelude::*;

use super::converters;
use super::errors::{format_import_error, ConverterError, ConverterResult, ImportError};
use super::field_ref::FieldRef;
use super::records;

/// The `methods()` of `IrFieldsConverter`, in the order of the Python file.
pub fn methods() -> Vec<Method> {
    vec![
        Method::new("_format_import_error", _format_import_error).model(),
        Method::new("_get_import_field_path", _get_import_field_path),
        Method::new("for_model", for_model).model(),
        Method::new("to_field", to_field).model(),
        Method::new("_str_to_json", _str_to_json),
        Method::new("_str_to_properties_definition", _str_to_properties_definition),
        Method::new("_str_to_properties", _str_to_properties),
        Method::new("_str_to_boolean", _str_to_boolean).model(),
        Method::new("_str_to_integer", _str_to_integer).model(),
        Method::new("_str_to_float", _str_to_float).model(),
        // _str_to_monetary = _str_to_float
        Method::new("_str_to_monetary", _str_to_monetary).model(),
        Method::new("_str_id", _str_id).model(),
        // _str_to_reference = _str_to_char = _str_to_text = _str_to_binary = _str_to_html = _str_id
        Method::new("_str_to_reference", _str_to_reference).model(),
        Method::new("_str_to_char", _str_to_char).model(),
        Method::new("_str_to_text", _str_to_text).model(),
        Method::new("_str_to_binary", _str_to_binary).model(),
        Method::new("_str_to_html", _str_to_html).model(),
        Method::new("_str_to_date", _str_to_date).model(),
        Method::new("_input_tz", _input_tz).model(),
        Method::new("_str_to_datetime", _str_to_datetime).model(),
        Method::new("_get_boolean_translations", _get_boolean_translations).model(),
        Method::new("_get_selection_translations", _get_selection_translations).model(),
        Method::new("_str_to_selection", _str_to_selection).model(),
        Method::new("db_id_for", db_id_for).model(),
        Method::new("_xmlid_to_record_id", _xmlid_to_record_id),
        Method::new("_referencing_subfield", _referencing_subfield),
        Method::new("_str_to_many2one", _str_to_many2one).model(),
        Method::new("_str_to_many2one_reference", _str_to_many2one_reference).model(),
        Method::new("_str_to_many2many", _str_to_many2many).model(),
        Method::new("_str_to_one2many", _str_to_one2many).model(),
    ]
}

/// Bind `(model, field, value, savepoint)` -- the parameters the converters
/// take -- from the method-call arguments.
async fn converter_params(
    self_: &Records,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<(Records, FieldRef, Value)> {
    let mut p = Params::new(args, kwargs);
    let model_name: String = p.get("model", String::new())?;
    let field_value: Value = p.get("field", Value::Null)?;
    let value: Value = p.get("value", Value::Null)?;
    let _savepoint: Option<Value> = p.opt("savepoint")?;
    p.done()?;
    let model = self_.env().try_model(&model_name)?;
    let field = FieldRef::from_value(&field_value, &model)?;
    Ok((model, field, value))
}

/// The `(value, warnings)` of a converter as a method result; the raised
/// exceptions become the error of the call, like Python's propagation out of
/// `raise`.
fn ret_from_converter(result: ConverterResult) -> OdooResult<Ret> {
    match result {
        Ok((value, warnings)) => {
            let warnings = Value::from_vec(warnings.iter().map(ImportError::to_value));
            Ok(Ret::Value(v!([value, warnings])))
        }
        Err(error) => Err(error.into_odoo_error()),
    }
}

method! {
    /// `_format_import_error(error_type, error_msg, error_params=(),
    /// error_args=None)` (ir_fields.py:48): sanitize the error params for
    /// later formatting by the import system and build the exception
    /// instance (returned as `[type_name, args...]`).
    pub async fn _format_import_error(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let error_type: String = p.get("error_type", String::new())?;
        let error_msg: String = p.get("error_msg", String::new())?;
        let error_params: Value = p.get("error_params", Value::Tuple(Vec::new()))?;
        let error_args: Option<Value> = p.opt("error_args")?;
        p.done()?;
        let error = format_import_error(&error_type, &error_msg, &error_params, error_args)?;
        Ok(Ret::Value(error.to_value()))
    }
}

method! {
    /// `_get_import_field_path(field, value)` (ir_fields.py:60): rebuild the
    /// field path for import error attribution to the right field.
    pub async fn _get_import_field_path(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field: String = p.get("field", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let path = records::import_field_path(recs, &field, &value).await?;
        Ok(Ret::Value(Value::from_vec(path)))
    }
}

method! {
    /// `for_model(model, fromtype=str, *, savepoint)` (ir_fields.py:97).
    /// Python returns a converter callable; the calling convention cannot
    /// return closures, so the port applies it to one ``record``: the method
    /// takes the record dict (keyword ``record``) and returns
    /// `[converted, messages]`, where ``messages`` collects the
    /// `(field, exception)` pairs the `log` callback would have received
    /// (each exception as `[type_name, args...]`).
    pub async fn for_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model", String::new())?;
        let fromtype: String = p.get("fromtype", "str".to_string())?;
        let record: Value = p.get("record", Value::Null)?;
        let _savepoint: Option<Value> = p.opt("savepoint")?;
        p.done()?;
        let model = recs.env().try_model(&model_name)?;
        let record = record.as_object().cloned().ok_or_else(|| {
            odoo::OdooError::internal("for_model expects a record dict")
        })?;
        let mut messages: Vec<Value> = Vec::new();
        let converted = records::for_model_convert(
            recs,
            &model,
            &record,
            &mut |field, exception| {
                messages.push(v!([Value::from(field), exception.to_value()]));
                Ok(())
            },
            &fromtype,
            None,
        )
        .await?;
        let messages = Value::from_vec(messages);
        Ok(Ret::Value(v!([Value::Object(converted), messages])))
    }
}

method! {
    /// `to_field(model, field, fromtype=str, *, savepoint)` (ir_fields.py:161):
    /// fetches a converter for the provided field object, from the specified
    /// type. Python returns a `functools.partial`; the port returns the
    /// Python method name of the converter (`None` when the field type has
    /// none), to be called back with `(model, field, value, savepoint)`.
    pub async fn to_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model", String::new())?;
        let field_value: Value = p.get("field", Value::Null)?;
        let fromtype: String = p.get("fromtype", "str".to_string())?;
        let _savepoint: Option<Value> = p.opt("savepoint")?;
        p.done()?;
        let model = recs.env().try_model(&model_name)?;
        let field = FieldRef::from_value(&field_value, &model)?;
        match converters::to_field_converter(recs, &model, &field, &fromtype) {
            Some((name, _func)) => Ok(Ret::Value(Value::from(name))),
            None => Ok(Ret::None),
        }
    }
}

method! {
    /// `_str_to_json(model, field, value, savepoint)` (ir_fields.py:209).
    pub async fn _str_to_json(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (model, field, value) = converter_params(recs, args, kwargs).await?;
        let result = converters::str_to_json(recs, &model, &field, &value, None).await;
        ret_from_converter(result)
    }
}

method! {
    /// `_str_to_properties_definition(model, field, value, savepoint)`
    /// (ir_fields.py:216).
    pub async fn _str_to_properties_definition(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (model, field, value) = converter_params(recs, args, kwargs).await?;
        let result = converters::str_to_properties_definition(recs, &model, &field, &value, None).await;
        ret_from_converter(result)
    }
}

method! {
    /// `_str_to_properties(model, field, value, savepoint)` (ir_fields.py:227).
    pub async fn _str_to_properties(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (model, field, value) = converter_params(recs, args, kwargs).await?;
        let result = converters::str_to_properties(recs, &model, &field, &value, None).await;
        ret_from_converter(result)
    }
}

method! {
    /// `_str_to_boolean(model, field, value, savepoint)` (ir_fields.py:322).
    pub async fn _str_to_boolean(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (model, field, value) = converter_params(recs, args, kwargs).await?;
        let result = converters::str_to_boolean(recs, &model, &field, &value, None).await;
        ret_from_converter(result)
    }
}

method! {
    /// `_str_to_integer(model, field, value, savepoint)` (ir_fields.py:353).
    pub async fn _str_to_integer(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (model, field, value) = converter_params(recs, args, kwargs).await?;
        let result = converters::str_to_integer(recs, &model, &field, &value, None).await;
        ret_from_converter(result)
    }
}

method! {
    /// `_str_to_float(model, field, value, savepoint)` (ir_fields.py:364).
    pub async fn _str_to_float(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (model, field, value) = converter_params(recs, args, kwargs).await?;
        let result = converters::str_to_float(recs, &model, &field, &value, None).await;
        ret_from_converter(result)
    }
}

method! {
    /// `_str_to_monetary` -- `_str_to_monetary = _str_to_float`
    /// (ir_fields.py:374).
    pub async fn _str_to_monetary(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        _str_to_float(recs, args, kwargs, _cx).await
    }
}

method! {
    /// `_str_id(model, field, value, savepoint)` (ir_fields.py:377).
    pub async fn _str_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (model, field, value) = converter_params(recs, args, kwargs).await?;
        let result = converters::str_id(recs, &model, &field, &value, None).await;
        ret_from_converter(result)
    }
}

method! {
    /// `_str_to_reference` -- `_str_to_reference = _str_to_char = _str_to_text
    /// = _str_to_binary = _str_to_html = _str_id` (ir_fields.py:380).
    pub async fn _str_to_reference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        _str_id(recs, args, kwargs, _cx).await
    }
}

method! {
    /// `_str_to_char` -- an alias of `_str_id`.
    pub async fn _str_to_char(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        _str_id(recs, args, kwargs, _cx).await
    }
}

method! {
    /// `_str_to_text` -- an alias of `_str_id`.
    pub async fn _str_to_text(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        _str_id(recs, args, kwargs, _cx).await
    }
}

method! {
    /// `_str_to_binary` -- an alias of `_str_id`.
    pub async fn _str_to_binary(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        _str_id(recs, args, kwargs, _cx).await
    }
}

method! {
    /// `_str_to_html` -- an alias of `_str_id`.
    pub async fn _str_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        _str_id(recs, args, kwargs, _cx).await
    }
}

method! {
    /// `_str_to_date(model, field, value, savepoint)` (ir_fields.py:383).
    pub async fn _str_to_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (model, field, value) = converter_params(recs, args, kwargs).await?;
        let result = converters::str_to_date(recs, &model, &field, &value, None).await;
        ret_from_converter(result)
    }
}

method! {
    /// `_input_tz()` (ir_fields.py:396): the timezone the import datetimes
    /// are given in (returned by name; Python returns the tzinfo object).
    pub async fn _input_tz(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let name = records::input_tz_name(recs).await?;
        Ok(Ret::Value(Value::from(name)))
    }
}

method! {
    /// `_str_to_datetime(model, field, value, savepoint)` (ir_fields.py:400).
    pub async fn _str_to_datetime(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (model, field, value) = converter_params(recs, args, kwargs).await?;
        let result = converters::str_to_datetime(recs, &model, &field, &value, None).await;
        ret_from_converter(result)
    }
}

method! {
    /// `_get_boolean_translations(src)` (ir_fields.py:417): the translated
    /// variants of a boolean word, cached in `cr.cache`.
    pub async fn _get_boolean_translations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let src: String = p.get("src", String::new())?;
        p.done()?;
        let translations = records::get_boolean_translations(recs, &src).await?;
        Ok(Ret::Value(Value::from_vec(translations)))
    }
}

method! {
    /// `_get_selection_translations(field, src)` (ir_fields.py:434): the
    /// labels the installed languages use for the selection value ``src``.
    /// Python passes the `Field` object, which knows its model; the port
    /// takes a `[model_name, field_name]` pair (or a `{model_name, name}`
    /// dict).
    pub async fn _get_selection_translations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_value: Value = p.get("field", Value::Null)?;
        let src: String = p.get("src", String::new())?;
        p.done()?;
        let field = field_ref_with_model(&field_value, recs)?;
        let translations = records::get_selection_translations(recs, &field, &src).await?;
        Ok(Ret::Value(Value::from_vec(translations)))
    }
}

/// The `field` argument of `_get_selection_translations`: a
/// `[model_name, field_name]` pair or a `{model_name, name}` dict (Python
/// passes the `Field` object, which knows its model).
fn field_ref_with_model(value: &Value, self_: &Records) -> OdooResult<FieldRef> {
    let (model_name, field_name) = match value {
        Value::Array(items) | Value::Tuple(items) if items.len() == 2 => {
            let model_name = items[0].as_str().ok_or_else(|| {
                odoo::OdooError::internal("expected [model_name, field_name]")
            })?;
            let field_name = items[1].as_str().ok_or_else(|| {
                odoo::OdooError::internal("expected [model_name, field_name]")
            })?;
            (model_name.to_string(), field_name.to_string())
        }
        Value::Object(object) if object.contains_key("model_name") => {
            (object.string("model_name")?.to_string(), object.string("name")?.to_string())
        }
        other => {
            return Err(odoo::OdooError::internal(format!(
                "expected a [model_name, field_name] pair or a {{model_name, name}} dict, got {}",
                other.py_repr()
            )));
        }
    };
    let model = self_.env().try_model(&model_name)?;
    Ok(FieldRef::Def(model.class().get_field(&field_name)?.clone()))
}

method! {
    /// `_str_to_selection(model, field, value, savepoint)` (ir_fields.py:461).
    pub async fn _str_to_selection(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (model, field, value) = converter_params(recs, args, kwargs).await?;
        let result = converters::str_to_selection(recs, &model, &field, &value, None).await;
        ret_from_converter(result)
    }
}

method! {
    /// `db_id_for(model, field, subfield, value, savepoint)` (ir_fields.py:492).
    pub async fn db_id_for(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model", String::new())?;
        let field_value: Value = p.get("field", Value::Null)?;
        // subfield is Python `None` (the empty string here) for a
        // name_search, `id` for an external id and `.id` for a database id
        let subfield: Option<String> = p.opt("subfield")?;
        let value: Value = p.get("value", Value::Null)?;
        let _savepoint: Option<Value> = p.opt("savepoint")?;
        p.done()?;
        let model = recs.env().try_model(&model_name)?;
        let field = FieldRef::from_value(&field_value, &model)?;
        let subfield = subfield.unwrap_or_default();
        let result =
            records::db_id_for(recs, &model, &field, &subfield, &value, None).await;
        ret_from_converter(result)
    }
}

method! {
    /// `_xmlid_to_record_id(xmlid, model)` (ir_fields.py:610): the record id
    /// of the given external id (`None` when there is none).
    pub async fn _xmlid_to_record_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let xmlid: String = p.get("xmlid", String::new())?;
        let model_name: String = p.get("model", String::new())?;
        p.done()?;
        let model = recs.env().try_model(&model_name)?;
        let id = records::xmlid_to_record_id(recs, &xmlid, &model).await.map_err(ConverterError::into_odoo_error)?;
        Ok(Ret::Value(id))
    }
}

method! {
    /// `_referencing_subfield(record)` (ir_fields.py:635): the subfield to
    /// use for referencing, as `[subfield, warnings]`.
    pub async fn _referencing_subfield(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record: Value = p.get("record", Value::Null)?;
        p.done()?;
        let (subfield, warnings) =
            records::referencing_subfield(recs, &record).map_err(ConverterError::into_odoo_error)?;
        let warnings = Value::from_vec(warnings.iter().map(ImportError::to_value));
        Ok(Ret::Value(v!([Value::from(subfield), warnings])))
    }
}

method! {
    /// `_str_to_many2one(model, field, values, savepoint)` (ir_fields.py:659).
    pub async fn _str_to_many2one(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (model, field, value) = converter_params(recs, args, kwargs).await?;
        let result = converters::str_to_many2one(recs, &model, &field, &value, None).await;
        ret_from_converter(result)
    }
}

method! {
    /// `_str_to_many2one_reference(model, field, value, savepoint)`
    /// (ir_fields.py:669).
    pub async fn _str_to_many2one_reference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (model, field, value) = converter_params(recs, args, kwargs).await?;
        let result = converters::str_to_many2one_reference(recs, &model, &field, &value, None).await;
        ret_from_converter(result)
    }
}

method! {
    /// `_str_to_many2many(model, field, value, savepoint)` (ir_fields.py:673).
    pub async fn _str_to_many2many(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (model, field, value) = converter_params(recs, args, kwargs).await?;
        let result = converters::str_to_many2many(recs, &model, &field, &value, None).await;
        ret_from_converter(result)
    }
}

method! {
    /// `_str_to_one2many(model, field, records, savepoint)` (ir_fields.py:695).
    pub async fn _str_to_one2many(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (model, field, value) = converter_params(recs, args, kwargs).await?;
        let result = converters::str_to_one2many(recs, &model, &field, &value, None).await;
        ret_from_converter(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::method::Method;
    use odoo_orm::registry::Registry;
    use std::sync::Arc;

    /// A minimal `block_on` for the async tests (the futures complete on the
    /// first poll on the detached environment).
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
        static VTABLE: RawWakerVTable = RawWakerVTable::new(
            |_| RawWaker::new(std::ptr::null(), &VTABLE),
            |_| {},
            |_| {},
            |_| {},
        );
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    /// Run a registered method directly, like the dispatcher does.
    fn call<'a>(
        recs: &'a Records,
        name: &'static str,
        func: odoo_orm::method::MethodFn,
        args: &'a [Value],
        kwargs: &'a Object,
    ) -> OdooResult<Ret> {
        let chain = Arc::new(MethodChain::from_methods(vec![Method::new(name, func)]));
        let mut cx = MethodCtx::new(Arc::clone(&chain), 0);
        block_on(func(recs, args, kwargs, &mut cx))
    }

    fn test_env() -> (Environment, Records, Records) {
        let mut registry = Registry::init("test_ir_fields_methods", Vec::new());
        let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partner.fields.insert("name".into(), FieldDef::char("name"));
        partner.fields.insert("active".into(), FieldDef::boolean("active"));
        registry.set_model("res.partner", Arc::new(partner));
        super::records::install_test_stubs(&mut registry);
        let env = Environment::detached(Arc::new(registry));
        let converter = env.model("ir.fields.converter");
        let model = env.model("res.partner");
        (env, converter, model)
    }

    /// The registered `_str_to_boolean` binds its parameters like the Python
    /// method (positional or by keyword).
    #[test]
    fn test_registered_str_to_boolean_binding() {
        let (env, converter, model) = test_env();

        // positional (model, field, value)
        let result = call(
            &converter,
            "_str_to_boolean",
            _str_to_boolean,
            &[v!("res.partner"), v!("active"), v!("yes")],
            &Object::new(),
        )
        .unwrap();
        let Ret::Value(value) = result else { panic!("expected a value") };
        assert_eq!(value.idx(0), Some(&Value::Bool(true)));
        assert_eq!(value.idx(1).and_then(Value::as_slice).map(|items| items.len()), Some(0));

        // by keyword
        let result = call(
            &converter,
            "_str_to_boolean",
            _str_to_boolean,
            &[],
            &vals!({"model": "res.partner", "field": "active", "value": "0"}),
        )
        .unwrap();
        let Ret::Value(value) = result else { panic!("expected a value") };
        assert_eq!(value.idx(0), Some(&Value::Bool(false)));

        // an unknown value warns, keeping the `%(field)s` template
        let result = call(
            &converter,
            "_str_to_boolean",
            _str_to_boolean,
            &[v!("res.partner"), v!("active"), v!("maybe")],
            &Object::new(),
        )
        .unwrap();
        let Ret::Value(value) = result else { panic!("expected a value") };
        let warning = value.idx(1).and_then(Value::as_slice).unwrap().first().unwrap().clone();
        assert_eq!(warning.idx(0).and_then(Value::as_str), Some("ValueError"));
        assert_eq!(
            warning.idx(1).and_then(Value::as_str),
            Some("Unknown value 'maybe' for boolean field '%(field)s'")
        );
        let _ = (env, model);
    }

    /// The registered `to_field` returns the converter method name.
    #[test]
    fn test_registered_to_field() {
        let (env, converter, _model) = test_env();
        let result = call(
            &converter,
            "to_field",
            to_field,
            &[v!("res.partner"), v!("active")],
            &Object::new(),
        )
        .unwrap();
        let Ret::Value(name) = result else { panic!("expected a value") };
        assert_eq!(name.as_str(), Some("_str_to_boolean"));
        let _ = env;
    }

    /// The registered `_referencing_subfield` returns `[subfield, warnings]`.
    #[test]
    fn test_registered_referencing_subfield() {
        let (env, converter, _model) = test_env();
        let result = call(
            &converter,
            "_referencing_subfield",
            _referencing_subfield,
            &[v!({"": "Mitchell Admin"})],
            &Object::new(),
        )
        .unwrap();
        let Ret::Value(value) = result else { panic!("expected a value") };
        assert_eq!(value.idx(0), Some(&v!("")));
        assert_eq!(value.idx(1).and_then(Value::as_slice).map(|items| items.len()), Some(0));
        let _ = env;
    }
}
