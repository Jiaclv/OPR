//! Port of `odoo/addons/base/models/ir_embedded_actions.py` (unit base-mixins).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};

/// `ir.embedded.actions` (a `models.Model`): user-specific embedded actions.
pub struct IrEmbeddedActions;

impl ModelDef for IrEmbeddedActions {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        // `models.Constraint` derives its name from the class attribute
        // (`__set_name__` strips the leading underscore).
        ModelMeta::new("ir.embedded.actions")
            .description("Embedded Action")
            .order("sequence, id")
            .sql_constraint(SqlConstraint::new(
                "check_only_one_action_defined",
                "CHECK(\n            (action_id IS NOT NULL AND python_method IS NULL)\n            OR (action_id IS NULL AND python_method IS NOT NULL)\n        )",
                "Constraint to ensure that either an XML action or a python_method is defined, but not both.",
            ))
            .sql_constraint(SqlConstraint::new(
                "check_python_method_requires_name",
                "CHECK(NOT (python_method IS NOT NULL AND name IS NULL))",
                "Constraint to ensure that if a python_method is defined, then the name must also be defined.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").translate(true),
            FieldDef::integer("sequence"),
            FieldDef::many2one("parent_action_id", "ir.actions.act_window")
                .required(true)
                .string("Parent Action")
                .ondelete("cascade"),
            FieldDef::integer("parent_res_id").string("Active Parent Id"),
            FieldDef::char("parent_res_model").string("Active Parent Model").required(true),
            // It is required to have either action_id or python_method
            FieldDef::many2one("action_id", "ir.actions.actions").string("Action").ondelete("cascade"),
            FieldDef::char("python_method").help("Python method returning an action"),
            FieldDef::many2one("user_id", "res.users")
                .string("User")
                .help("User specific embedded action. If empty, shared embedded action")
                .ondelete("cascade"),
            FieldDef::boolean("is_deletable").compute("_compute_is_deletable"),
            FieldDef::char("default_view_mode")
                .string("Default View")
                .help("Default view (if none, default view of the action is taken)"),
            FieldDef::one2many("filter_ids", "ir.filters", "embedded_action_id")
                .help("Default filter of the embedded action (if none, no filters)"),
            FieldDef::boolean("is_visible")
                .string("Embedded visibility")
                .help("Computed field to check if the record should be visible according to the domain")
                .compute("_compute_is_visible"),
            FieldDef::char("domain")
                .default(v!("[]"))
                .help("Domain applied to the active id of the parent model"),
            FieldDef::char("context")
                .default(v!("{}"))
                .help("Context dictionary as Python expression, empty by default (Default: {})"),
            FieldDef::many2many("groups_ids", "res.groups", "ir_embedded_actions_res_groups_rel", "ir_embedded_actions_id", "res_groups_id")
                .help("Groups that can execute the embedded action. Leave empty to allow everybody."),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("create", create).create_multi(),
            Method::new("_compute_display_name", _compute_display_name)
                .depends(&["action_id.display_name", "name"]),
            Method::new("_compute_is_deletable", _compute_is_deletable),
            Method::new("_compute_is_visible", _compute_is_visible),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_if_action_deletable", _unlink_if_action_deletable).ondelete(false),
            Method::new("_get_readable_fields", _get_readable_fields),
        ]
    }
}

/// Whether an external id marks a user-created record: every xmlid of the
/// record must start with `__export__` or `__custom__`
/// (ir_embedded_actions.py:71-73).
fn is_deletable_external_id(ex_id: &str) -> bool {
    ex_id.starts_with("__export__") || ex_id.starts_with("__custom__")
}

/// The `python_method`/`action_id` conflict resolution of `create`
/// (ir_embedded_actions.py:49-54): when both keys are given, keep the truthy
/// one -- the action surely comes from the python method when it is set.
fn resolve_action_python_method_conflict(vals: &mut Object) {
    if vals.contains_key("python_method") && vals.contains_key("action_id") {
        if vals.get("python_method").map(Value::is_truthy).unwrap_or(false) {
            // then remove the action_id since the action surely given by the python method.
            vals.shift_remove("action_id");
        } else {
            // remove python_method in the vals since the vals is falsy.
            vals.shift_remove("python_method");
        }
    }
}

odoo_orm::method! {
    /// `create(self, vals_list)` (`@api.model_create_multi`): the name by
    /// default is computed based on the triggered action if a action_id is
    /// defined (ir_embedded_actions.py:44).
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;

        let mut new_vals_list = vals_list.clone();
        for vals in &mut new_vals_list {
            let Some(vals) = vals.as_object_mut() else { continue };
            if !vals.contains_key("name") {
                let action_id = vals.val::<Value>("action_id")?;
                let id = odoo_orm::identifiers::Id::from_value(&action_id)?;
                let action = recs.model("ir.actions.actions").browse(id);
                let name = action.get("name").await?;
                vals.insert("name".to_string(), name);
            }
            resolve_action_python_method_conflict(vals);
        }
        cx.call_super(recs, &[Value::from_vec(new_vals_list)], kwargs).await
    }
}

odoo_orm::method! {
    /// `_compute_display_name(self)` (ir_embedded_actions.py:58).
    async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let action_id = record.get("action_id").await?;
            if action_id.is_truthy() {
                // User might not have access to the linked action, so we need
                // to use sudo to read the display_name.
                let display_name = record.recs("action_id").await?.sudo(true).get("display_name").await?;
                record.set("display_name", display_name).await?;
            } else {
                let name = record.get("name").await?;
                record.set("display_name", name).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_is_deletable(self)`: the record is deletable if it hasn't
    /// been created from a xml record (i.e. is not a default embedded action)
    /// (ir_embedded_actions.py:67).
    async fn _compute_is_deletable(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `external_ids = self._get_external_ids()` -- a dict keyed by
        // id; the port keeps (id, [xmlid, ...]) pairs in recordset order
        let external_ids = recs.get_external_ids().await?;
        for record in recs.iter() {
            let id = record.id()?;
            let record_external_ids = external_ids
                .iter()
                .find(|(record_id, _)| record_id == &id)
                .map(|(_, xmlids)| xmlids)
                .cloned()
                .unwrap_or_default();
            let is_deletable = record_external_ids.iter().all(|ex_id| is_deletable_external_id(ex_id));
            record.set("is_deletable", is_deletable).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_is_visible(self)`: compute if the record should be visible to
    /// the user based on the domain applied to the active id of the parent
    /// model and based on the groups allowed to access the record
    /// (ir_embedded_actions.py:77).
    async fn _compute_is_visible(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let active_id = recs.env().context().get("active_id").and_then(Value::to_i64);
        let Some(active_id) = active_id.filter(|active_id| *active_id != 0) else {
            recs.set("is_visible", false).await?;
            return Ok(Ret::None);
        };
        let domain_id = Value::from_vec([Value::from_vec([v!("id"), v!("="), Value::from(active_id)])]);
        // Python: `self.grouped('parent_res_model')` -- a dict str -> records
        let grouped = recs.grouped_field("parent_res_model").await?;
        for (parent_res_model, (_value, records)) in grouped {
            let active_model_record =
                recs.env().model(&parent_res_model).search(&domain_id, 0, None, Some("id")).await?;
            for record in records.iter() {
                let action_groups = record.recs("groups_ids").await?;
                // Python: `hasattr(self.env[parent_res_model], record.python_method)`
                let python_method = record.get("python_method").await?;
                let is_valid_method = match python_method.as_str() {
                    Some(python_method) if !python_method.is_empty() => recs
                        .env()
                        .registry()
                        .get_model(&parent_res_model)?
                        .method_chain(python_method)
                        .is_some(),
                    _ => true,
                };
                let all_group_ids = recs.env().user().recs("all_group_ids").await?;
                let groups_ok =
                    action_groups.is_empty() || !action_groups.intersect(&all_group_ids)?.is_empty();
                if is_valid_method && groups_ok {
                    // Python: `literal_eval(record.domain or '[]')`
                    let domain_str = record.get("domain").await?;
                    let domain_str = domain_str.as_str().filter(|s| !s.is_empty()).unwrap_or("[]");
                    let domain_value = odoo_tools::safe_eval::const_eval(domain_str)?;
                    let domain_model = Domain::new(&domain_value)?;
                    let parent_res_id = record.get("parent_res_id").await?;
                    let parent_res_id_ok = parent_res_id.is_null()
                        || parent_res_id.py_eq(&Value::from(false))
                        || parent_res_id.py_eq(&Value::from(active_id));
                    let user_id = record.get("user_id").await?;
                    let user_id_ok = match user_id.as_i64() {
                        Some(user_id) => user_id == recs.env().uid(),
                        // an empty many2one reads as False in Python
                        None => true,
                    };
                    let matching = active_model_record.filtered_domain(&domain_model).await?;
                    let is_visible = parent_res_id_ok && user_id_ok && !matching.is_empty();
                    record.set("is_visible", is_visible).await?;
                } else {
                    record.set("is_visible", false).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_unlink_if_action_deletable(self)` (`@api.ondelete(at_uninstall=False)`):
    /// delete the filters linked to a embedded action
    /// (ir_embedded_actions.py:100).
    async fn _unlink_if_action_deletable(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let is_deletable = record.get("is_deletable").await?;
            if !is_deletable.is_truthy() {
                return Err(OdooError::user("You cannot delete a default embedded action"));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_readable_fields(self)`: return the list of fields that are safe
    /// to read (ir_embedded_actions.py:105). Python returns a set; the port
    /// keeps the names in declaration order.
    async fn _get_readable_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::from_vec([
            v!("name"),
            v!("parent_action_id"),
            v!("parent_res_id"),
            v!("parent_res_model"),
            v!("action_id"),
            v!("python_method"),
            v!("user_id"),
            v!("is_deletable"),
            v!("default_view_mode"),
            v!("filter_ids"),
            v!("domain"),
            v!("context"),
            v!("groups_ids"),
        ])))
    }
}

/// The classes of this Python file, for `mixins::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrEmbeddedActions)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The external-id rule of `_compute_is_deletable`
    /// (ir_embedded_actions.py:71-73).
    #[test]
    fn test_is_deletable_external_id() {
        assert!(is_deletable_external_id("__export__.partner.5"));
        assert!(is_deletable_external_id("__custom__.my_action"));
        assert!(!is_deletable_external_id("base.ir_embedded_actions_demo"));
        assert!(!is_deletable_external_id(""));
        // Python: `all(...)` over an empty list of xmlids is True
        let empty: Vec<String> = Vec::new();
        assert!(empty.iter().all(|ex| is_deletable_external_id(ex)));
    }

    /// The conflict resolution of `create` (ir_embedded_actions.py:49-54).
    #[test]
    fn test_resolve_action_python_method_conflict() {
        // a truthy python_method wins: the action_id is removed
        let mut vals = vals! {"action_id": 42, "python_method": "get_my_action"};
        resolve_action_python_method_conflict(&mut vals);
        assert!(!vals.contains_key("action_id"));
        assert_eq!(vals.get("python_method").and_then(Value::as_str), Some("get_my_action"));

        // a falsy python_method is removed, the action_id kept
        let mut vals = vals! {"action_id": 42, "python_method": null};
        resolve_action_python_method_conflict(&mut vals);
        assert_eq!(vals.get("action_id").and_then(Value::as_i64), Some(42));
        assert!(!vals.contains_key("python_method"));

        // only one of the two: nothing changes
        let mut vals = vals! {"action_id": 42};
        resolve_action_python_method_conflict(&mut vals);
        assert_eq!(vals.len(), 1);
        let mut vals = vals! {"python_method": "run"};
        resolve_action_python_method_conflict(&mut vals);
        assert_eq!(vals.len(), 1);
    }

    /// The model declaration: order, description and the two SQL constraints
    /// whose names Python derives from the attribute names.
    #[test]
    fn test_meta_and_constraints() {
        let meta = IrEmbeddedActions.meta();
        assert_eq!(meta.name.as_deref(), Some("ir.embedded.actions"));
        assert_eq!(meta.description.as_deref(), Some("Embedded Action"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));
        let names: Vec<&str> = meta.sql_constraints.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["check_only_one_action_defined", "check_python_method_requires_name"]);
        assert!(meta.sql_constraints[0].definition.contains("action_id IS NOT NULL"));
    }

    /// `_get_readable_fields`: the readable field names
    /// (ir_embedded_actions.py:108-111).
    #[test]
    fn test_readable_fields_list() {
        let expected = [
            "name",
            "parent_action_id",
            "parent_res_id",
            "parent_res_model",
            "action_id",
            "python_method",
            "user_id",
            "is_deletable",
            "default_view_mode",
            "filter_ids",
            "domain",
            "context",
            "groups_ids",
        ];
        let fields = IrEmbeddedActions.fields();
        for name in expected {
            assert!(fields.iter().any(|f| f.name == name), "field {name} declared");
        }
    }
}
