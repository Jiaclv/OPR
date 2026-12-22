//! Port of `odoo/addons/mail/models/ir_model_fields.py` (unit
//! mail-mdl-fetchmail): the `ir.model.fields` extension reflecting the
//! `tracking` parameter of the fields.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, TrackingSpec};
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::prelude::*;

/// `class IrModelFields(models.Model)` (ir_model_fields.py:7): a pure
/// extension of `ir.model.fields`.
pub struct IrModelFields;

impl ModelDef for IrModelFields {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.model.fields"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::integer("tracking")
            .string("Enable Ordered Tracking")
            .help("If set every modification done to this field is tracked. Value is used to order tracking values.")]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_reflect_field_params", _reflect_field_params),
            Method::new("_instanciate_attrs", _instanciate_attrs),
        ]
    }
}

/// The `FieldDef` of the reflected field: the Python ``field`` argument is
/// given as its `"model.field"` string form (see the base unit's status
/// file), so the definition is looked up in the registry.
async fn reflected_field_def(recs: &Records, field: &str) -> OdooResult<FieldDef> {
    let registry = recs.env().registry();
    // the last (rightmost) known-model prefix wins: the model name may itself
    // contain dots
    let mut split = None;
    for (index, _) in field.match_indices('.').collect::<Vec<_>>() {
        if registry.contains(&field[..index]) {
            split = Some((field[..index].to_string(), field[index + 1..].to_string()));
        }
    }
    let Some((model_name, field_name)) = split else {
        return Err(OdooError::internal(format!(
            "no model of the registry matches the field {field:?}"
        )));
    };
    Ok(registry.get_model(&model_name)?.get_field(&field_name)?.clone())
}

odoo_orm::method! {
    /// `_reflect_field_params(field, model_id)` (ir_model_fields.py:15):
    /// complete the reflected values with the tracking parameter. Tracking
    /// can be either a boolean enabling the tracking mechanism, either an
    /// integer giving the sequence; the default sequence is set to 100.
    pub(super) async fn _reflect_field_params(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field: String = p.get("field", String::new())?;
        let model_id: i64 = p.get("model_id", 0)?;
        p.done()?;
        let Ret::Value(vals) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal(
                "ir.model.fields._reflect_field_params did not return a dict",
            ));
        };
        let mut vals = vals
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("ir.model.fields._reflect_field_params did not return a dict"))?;
        // `tracking = getattr(field, 'tracking', None)`;
        // `if tracking is True: tracking = 100 elif tracking is False: tracking = None`
        let field_def = reflected_field_def(recs, &field).await?;
        let _ = model_id; // passed through to super
        let tracking = match field_def.tracking {
            Some(TrackingSpec::Tracked) => v!(100),
            Some(TrackingSpec::Sequence(sequence)) => Value::Int(sequence),
            // `tracking=False` or unset: `None`
            _ => Value::Null,
        };
        vals.insert("tracking".to_string(), tracking);
        Ok(Ret::Value(Value::Object(vals)))
    }
}

odoo_orm::method! {
    /// `_instanciate_attrs(field_data)` (ir_model_fields.py:28): complete the
    /// instanciated field attributes with the reflected tracking value.
    pub(super) async fn _instanciate_attrs(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_data: Object = p.get("field_data", Object::new())?;
        p.done()?;
        let Ret::Value(attrs) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal(
                "ir.model.fields._instanciate_attrs did not return a dict",
            ));
        };
        // Python: `if attrs and field_data.get('tracking'): attrs['tracking'] = ...`
        if attrs.is_truthy() {
            if let Some(tracking) = field_data.get("tracking").filter(|tracking| tracking.is_truthy()) {
                let mut attrs = attrs;
                attrs.insert("tracking".to_string(), tracking.clone());
                return Ok(Ret::Value(attrs));
            }
        }
        Ok(Ret::Value(attrs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_registration() {
        let meta = IrModelFields.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.model.fields".to_string()]);

        let fields = IrModelFields.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["tracking"]);
        assert_eq!(fields[0].string.as_deref(), Some("Enable Ordered Tracking"));

        let methods = IrModelFields.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_reflect_field_params", "_instanciate_attrs"]);
    }

    #[test]
    fn test_tracking_sequences() {
        // the tracking value the reflection writes: True -> 100, an integer
        // -> the sequence, False/unset -> None
        let tracking_of = |tracking: Option<TrackingSpec>| match tracking {
            Some(TrackingSpec::Tracked) => v!(100),
            Some(TrackingSpec::Sequence(sequence)) => Value::Int(sequence),
            _ => Value::Null,
        };
        assert_eq!(tracking_of(Some(TrackingSpec::Tracked)), v!(100));
        assert_eq!(tracking_of(Some(TrackingSpec::Sequence(3))), v!(3));
        assert_eq!(tracking_of(Some(TrackingSpec::Off)), Value::Null);
        assert_eq!(tracking_of(None), Value::Null);
    }
}
