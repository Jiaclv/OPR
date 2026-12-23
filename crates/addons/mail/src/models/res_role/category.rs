//! Port of `odoo/addons/mail/models/discuss/discuss_category.py` (unit
//! mail-mdl-res_role): the `DiscussCategory` model (`discuss.category`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;

use super::{db_id, ret_value};

/// `class DiscussCategory(models.Model)` (discuss/discuss_category.py:9):
/// `_inherit = ["bus.sync.mixin", "bus.listener.mixin"]`.
pub struct DiscussCategory;

impl ModelDef for DiscussCategory {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["bus.sync.mixin".to_string(), "bus.listener.mixin".to_string()],
            ..ModelMeta::new("discuss.category") // _name
                .description("Discussion Category") // _description
                .sql_constraint(SqlConstraint::new(
                    // `_name_unique = models.Constraint("UNIQUE(name)", ...)`:
                    // the SQL object name is the attribute name minus its
                    // leading underscore (`TableObject.__set_name__`)
                    "name_unique",
                    "UNIQUE(name)",
                    "The category name must be unique",
                ))
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // description
            FieldDef::char("name").string("Name").required(true),
            FieldDef::one2many("channel_ids", "discuss.channel", "discuss_category_id").string("Channels"),
            FieldDef::integer("sequence").string("Sequence").default("_default_sequence"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_default_sequence", _default_sequence),
            Method::new("_sync_field_names", _sync_field_names),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_sync_to_channel", _unlink_sync_to_channel).ondelete(false),
            Method::new("_get_bus_channel_access_token", _get_bus_channel_access_token),
            Method::new("_store_category_fields", _store_category_fields),
        ]
    }
}

method! {
    /// `_default_sequence(self)` (discuss/discuss_category.py:14): the default
    /// of the ``sequence`` field.
    pub async fn _default_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `return (self.search([], order="sequence desc", limit=1).sequence or 0) + 1`
        let last = recs.search(&v!([]), 0, Some(1), Some("sequence desc")).await?;
        let sequence = if last.is_empty() { Value::Bool(false) } else { last.get("sequence").await? };
        let sequence = if sequence.is_truthy() { sequence.as_i64().unwrap_or(0) } else { 0 };
        Ok(Ret::Value(v!(sequence + 1)))
    }
}

method! {
    /// `_sync_field_names(self, res)` (discuss/discuss_category.py:25):
    /// override of `bus.sync.mixin`.
    pub async fn _sync_field_names(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `super()._sync_field_names(res)` — the mixin's empty body
        cx.call_super(recs, args, kwargs).await?;
        // Python: `self._store_category_fields(res[None])` — `res[None]` is the
        // `Store.FieldList` of the main channel, a `mail.tools.discuss.Store`
        // structure (mail tools unit)
        let _ = (res, db_id, ret_value);
        todo!("TODO(port): discuss_category.py:27 uses mail.tools.discuss.Store.FieldList res[None] (mail tools unit)")
    }
}

method! {
    /// `_unlink_sync_to_channel(self)` (discuss/discuss_category.py:30),
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn _unlink_sync_to_channel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python:
        //
        // ```python
        // stores = Store.Stores()
        // for category in self:
        //     for channel in category.channel_ids:
        //         stores[channel].delete(category)
        // ```
        // TODO(port): discuss_category.py:31 uses mail.tools.discuss.Store (mail tools unit)
        todo!("TODO(port): discuss_category.py:31 uses mail.tools.discuss.Store (mail tools unit)")
    }
}

method! {
    /// `_get_bus_channel_access_token(self)` (discuss/discuss_category.py:36):
    /// return a scoped limited access token that indicates the current
    /// category can be accessed in bus channels.
    ///
    /// :rtype: str
    pub async fn _get_bus_channel_access_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // Python: `limited_field_access_token(self, "id", scope="bus.channel")` —
        // the token is signed with the `database.secret` config parameter
        // (`misc.hmac(env, ...)`)
        let secret = ret_value(
            recs
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("database.secret")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?
        .to_string();
        let token = odoo_tools::misc::limited_field_access_token(
            recs.model_name(),
            db_id(&recs.id()?)?,
            "id",
            None,
            "bus.channel",
            secret.as_bytes(),
        )?;
        Ok(Ret::Value(v!(token)))
    }
}

method! {
    /// `_store_category_fields(self, res)` (discuss/discuss_category.py:45).
    pub async fn _store_category_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `res.attr("name"); res.attr("sequence");
        //     res.attr("bus_channel_access_token", lambda category: category._get_bus_channel_access_token())`
        // TODO(port): discuss_category.py:46 uses mail.tools.discuss.Store.FieldList (mail tools unit)
        todo!("TODO(port): discuss_category.py:46 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::FieldArgs;
    use std::sync::Arc;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = DiscussCategory;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("discuss.category"));
        assert_eq!(meta.description.as_deref(), Some("Discussion Category"));
        assert_eq!(meta.inherit, vec!["bus.sync.mixin".to_string(), "bus.listener.mixin".to_string()]);
        assert!(!meta.abstract_);
        // `_name_unique = models.Constraint("UNIQUE(name)", ...)`
        assert_eq!(meta.sql_constraints.len(), 1);
        let constraint = &meta.sql_constraints[0];
        assert_eq!(constraint.name, "name_unique");
        assert_eq!(constraint.definition, "UNIQUE(name)");
        assert_eq!(constraint.message, "The category name must be unique");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = DiscussCategory.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["name", "channel_ids", "sequence"]);
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // name: fields.Char('Name', required=True)
        let name = field("name");
        assert_eq!(name.ty, FieldType::Char);
        assert_eq!(name.string.as_deref(), Some("Name"));
        assert_eq!(name.required, Some(true));
        // channel_ids: One2many('discuss.channel', 'discuss_category_id', string='Channels')
        let channel_ids = field("channel_ids");
        assert_eq!(channel_ids.comodel(), Some("discuss.channel"));
        let FieldArgs::One2many { inverse_name, .. } = &channel_ids.args else {
            panic!("channel_ids is a one2many");
        };
        assert_eq!(inverse_name.as_deref(), Some("discuss_category_id"));
        assert_eq!(channel_ids.string.as_deref(), Some("Channels"));
        // sequence: Integer('Sequence', default=_default_sequence)
        let sequence = field("sequence");
        assert_eq!(sequence.ty, FieldType::Integer);
        assert_eq!(sequence.string.as_deref(), Some("Sequence"));
        assert_eq!(sequence.default.as_ref().and_then(|d| d.as_name()), Some("_default_sequence"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = DiscussCategory.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_default_sequence",
                "_sync_field_names",
                "_unlink_sync_to_channel",
                "_get_bus_channel_access_token",
                "_store_category_fields",
            ]
        );
        // @api.ondelete(at_uninstall=False)
        let ondelete = methods.iter().find(|m| m.name == "_unlink_sync_to_channel").unwrap();
        assert_eq!(ondelete.flags.ondelete.as_ref().map(|flag| flag.at_uninstall), Some(false));
    }

    /// An empty `discuss.category` recordset over a bare registry.
    fn test_category_recs() -> Records {
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::ModelClass;
        use odoo_orm::registry::Registry;

        let mut registry = Registry::init("discuss_category", Vec::new());
        let mut class = ModelClass::new("discuss.category", DiscussCategory.meta());
        for field in DiscussCategory.fields() {
            let mut field = field;
            field.setup_attrs("discuss.category", &field.name.clone());
            class.fields.insert(field.name.clone(), field);
        }
        registry.set_model("discuss.category", Arc::new(class));
        Environment::null_cursor(Arc::new(registry)).model("discuss.category")
    }

    /// The `MethodFn` of a registered method.
    fn method_fn(name: &str) -> odoo_orm::method::MethodFn {
        DiscussCategory
            .methods()
            .into_iter()
            .find(|m| m.name == name)
            .unwrap()
            .func
    }

    // The `_sync_field_names` chain: the override in front of the mixin's
    // empty body (so `call_super` has a next entry).
    method! {
        async fn fixture_sync_field_names_base(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::None)
        }
    }

    #[tokio::test]
    async fn test_default_sequence_starts_at_one_without_rows() {
        // `_default_sequence`: `(self.search([], order="sequence desc", limit=1).sequence or 0) + 1`
        // — on the null cursor the search returns no row, so the default is 1
        let recs = test_category_recs();
        let default_fn = method_fn("_default_sequence");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        let ret = default_fn(&recs, &[], &Object::new(), &mut cx).await.unwrap();
        assert_eq!(ret_value(ret, "_default_sequence").unwrap(), v!(1));
    }

    #[tokio::test]
    #[should_panic(expected = "TODO(port): discuss_category.py:27")]
    async fn test_sync_field_names_stays_a_todo() {
        let recs = test_category_recs();
        let sync_fn = method_fn("_sync_field_names");
        // the chain carries the base mixin body behind the override, like the
        // `_inherit = ["bus.sync.mixin", ...]` of the Python class
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![
            odoo_orm::method::Method::new("_sync_field_names", sync_fn),
            odoo_orm::method::Method::new("_sync_field_names", fixture_sync_field_names_base),
        ]));
        let mut cx = MethodCtx::new(chain, 0);
        let _ = sync_fn(&recs, &[v!({})], &Object::new(), &mut cx).await;
    }
}
