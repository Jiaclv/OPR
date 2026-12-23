//! Port of `odoo/addons/mail/models/res_role.py` (unit mail-mdl-res_role):
//! the `ResRole` model (`res.role`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::table_objects::TableObject;

use super::{db_id, ids_value_list, ret_value};

/// `class ResRole(models.Model)` (res_role.py:7): represents a role in the
/// system used to categorize users. Each role has a unique name and can be
/// associated with multiple users. Roles can be mentioned in messages to
/// notify all associated users.
pub struct ResRole;

impl ModelDef for ResRole {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.role") // _name
            .description(
                // _description (the three concatenated Python lines)
                "Represents a role in the system used to categorize users. \
                 Each role has a unique name and can be associated with multiple users. \
                 Roles can be mentioned in messages to notify all associated users.",
            )
            // `_unique_name = models.UniqueIndex("(name)", "A role with the same
            // name already exists.")` — the SQL object name is the attribute
            // name minus its leading underscore (`TableObject.__set_name__`).
            .index(TableObject::unique_index(
                "unique_name",
                "(name)",
                "A role with the same name already exists.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true),
            FieldDef::boolean("active").default(v!(true)),
            // `user_ids = fields.Many2many("res.users", relation="res_role_res_users_rel",
            // string="Users")` — the relation columns keep the Python defaults
            // (`res_role_id`, `res_users_id`, computed at setup).
            FieldDef::many2many("user_ids", "res.users", "res_role_res_users_rel", "", "").string("Users"),
            FieldDef::integer("user_ids_count").compute("_compute_user_ids_count"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends("user_ids")
            Method::new("_compute_user_ids_count", _compute_user_ids_count).depends(&["user_ids"]),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_except_linked_activities", _unlink_except_linked_activities).ondelete(false),
        ]
    }
}

method! {
    /// `_compute_user_ids_count(self)` (res_role.py:23), `@api.depends("user_ids")`.
    pub async fn _compute_user_ids_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `user_count_by_role = dict(self.env["res.users"]._read_group(
        //     [("role_ids", "in", self.ids)], ["role_ids"], ["__count"]))` — the
        // relational groupby values are ids in the port (contract §13), so the
        // dict is keyed by the role id.
        let mut count_by_role_id: std::collections::HashMap<i64, i64> = std::collections::HashMap::new();
        let rows = recs
            .model("res.users")
            ._read_group(
                &v!([v!(["role_ids", "in", Value::from_vec(ids_value_list(recs)?)])]),
                &["role_ids".to_string()],
                &["__count".to_string()],
                &[],
                0,
                None,
                None,
            )
            .await?;
        for row in rows {
            let Value::Tuple(columns) = row else {
                return Err(OdooError::internal("res.users._read_group did not return rows of tuples"));
            };
            let role_id = columns.first().and_then(Value::as_i64);
            let count = columns.get(1).and_then(Value::as_i64).unwrap_or(0);
            if let Some(role_id) = role_id {
                count_by_role_id.insert(role_id, count);
            }
        }
        for role in recs.iter() {
            // Python: `role.user_ids_count = user_count_by_role.get(role, 0)`
            let role_id = db_id(&role.id()?)?;
            let count = count_by_role_id.get(&role_id).copied().unwrap_or(0);
            role.set("user_ids_count", v!(count)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_unlink_except_linked_activities(self)` (res_role.py:33),
    /// `@api.ondelete(at_uninstall=False)`: prevent deletion of roles that are
    /// still in use as defaults or on unassigned activities.
    pub async fn _unlink_except_linked_activities(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let ids = Value::from_vec(ids_value_list(recs)?);
        let mut blocking_items: Vec<String> = Vec::new();
        // Python: `if unassigned := self.env['mail.activity'].sudo().search_count(
        //     [('role_id', 'in', self.ids), ('user_id', '=', False)])`
        let unassigned = ret_value(
            recs
                .model("mail.activity")
                .sudo(true)
                .call(
                    "search_count",
                    &[v!([v!(["role_id", "in", ids.clone()]), v!(["user_id", "=", false])])],
                    &Object::new(),
                )
                .await?,
            "mail.activity.search_count",
        )?;
        if unassigned.is_truthy() {
            blocking_items.push(format!("{} unassigned activity(ies)", unassigned));
        }
        // Python: `if act_types := self.env['mail.activity.type'].sudo().search(
        //     [('default_role_id', 'in', self.ids)])`
        let activity_type = recs.model("mail.activity.type");
        let act_types = super::ret_records(
            activity_type
                .sudo(true)
                .call("search", &[v!([v!(["default_role_id", "in", ids.clone()])])], &Object::new())
                .await?,
            &activity_type,
            "mail.activity.type.search",
        )?;
        if !act_types.is_empty() {
            // Python: `%(types)s` renders the list like `str([...])`
            let types = Value::from_vec(act_types.mapped("name").await?).to_string();
            blocking_items.push(format!("Activity Types: {types}"));
        }
        // Python: `if plans := self.env['mail.activity.plan.template'].sudo().search(
        //     [('role_id', 'in', self.ids)])`
        let plan_template = recs.model("mail.activity.plan.template");
        let plans = super::ret_records(
            plan_template
                .sudo(true)
                .call("search", &[v!([v!(["role_id", "in", ids.clone()])])], &Object::new())
                .await?,
            &plan_template,
            "mail.activity.plan.template.search",
        )?;
        if !plans.is_empty() {
            let plan_names = Value::from_vec(plans.mapped("display_name").await?).to_string();
            blocking_items.push(format!("Activity Plans: {plan_names}"));
        }
        // Python: `if server_actions := self.env['ir.actions.server'].sudo().search_count(
        //     [('activity_role_id', 'in', self.ids)])`
        let server_actions = ret_value(
            recs
                .model("ir.actions.server")
                .sudo(true)
                .call("search_count", &[v!([v!(["activity_role_id", "in", ids.clone()])])], &Object::new())
                .await?,
            "ir.actions.server.search_count",
        )?;
        if server_actions.is_truthy() {
            blocking_items.push(format!("{} Server Action(s)", server_actions));
        }
        if !blocking_items.is_empty() {
            // Python: `raise UserError(self.env._("You cannot delete these roles
            // because they are still in use in:\n- %(blocking_list)s\n\nPlease
            // archive the role(s) instead, or reassign these items.",
            // blocking_list="\n- ".join(blocking_items)))`
            let blocking_list = blocking_items.join("\n- ");
            return Err(OdooError::user(format!(
                "You cannot delete these roles because they are still in use in:\n\
                 - {blocking_list}\n\n\
                 Please archive the role(s) instead, or reassign these items."
            )));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::{FieldArgs, MethodSpec};
    use odoo_orm::table_objects::TableObjectKind;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = ResRole;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("res.role"));
        assert!(meta
            .description
            .as_deref()
            .unwrap()
            .starts_with("Represents a role in the system used to categorize users."));
        assert!(!meta.abstract_);
        // `_unique_name = models.UniqueIndex("(name)", ...)`: named after the
        // attribute minus its leading underscore.
        assert_eq!(meta.indexes.len(), 1);
        assert_eq!(meta.indexes[0].name, "unique_name");
        assert_eq!(meta.indexes[0].get_definition(), "UNIQUE INDEX (name)");
        let TableObjectKind::Index { unique, definition } = &meta.indexes[0].kind else {
            panic!("unique_name is an index");
        };
        assert!(unique);
        assert_eq!(definition, "(name)");
        assert_eq!(meta.indexes[0].message, "A role with the same name already exists.");
        assert!(meta.sql_constraints.is_empty());
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = ResRole.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["name", "active", "user_ids", "user_ids_count"]);
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // name: fields.Char(required=True)
        let name = field("name");
        assert_eq!(name.ty, FieldType::Char);
        assert_eq!(name.required, Some(true));
        // active: fields.Boolean(default=True)
        let active = field("active");
        assert_eq!(active.ty, FieldType::Boolean);
        assert!(matches!(&active.default, Some(MethodSpec::Static(value)) if value == &v!(true)));
        // user_ids: Many2many('res.users', relation='res_role_res_users_rel', string='Users')
        let user_ids = field("user_ids");
        assert_eq!(user_ids.comodel(), Some("res.users"));
        let FieldArgs::Many2many { relation, .. } = &user_ids.args else {
            panic!("user_ids is a many2many");
        };
        assert_eq!(relation.as_deref(), Some("res_role_res_users_rel"));
        assert_eq!(user_ids.string.as_deref(), Some("Users"));
        // user_ids_count: Integer(compute='_compute_user_ids_count')
        let count = field("user_ids_count");
        assert_eq!(count.ty, FieldType::Integer);
        assert_eq!(count.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_user_ids_count"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = ResRole.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_compute_user_ids_count", "_unlink_except_linked_activities"]);
        // @api.depends("user_ids")
        let compute = methods.iter().find(|m| m.name == "_compute_user_ids_count").unwrap();
        assert_eq!(compute.flags.depends, vec!["user_ids"]);
        // @api.ondelete(at_uninstall=False)
        let ondelete = methods.iter().find(|m| m.name == "_unlink_except_linked_activities").unwrap();
        assert_eq!(ondelete.flags.ondelete.as_ref().map(|flag| flag.at_uninstall), Some(false));
    }
}
