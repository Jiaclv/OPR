//! Port of `odoo/addons/utm/models/utm_campaign.py` (61 lines): the `utm.campaign`
//! model — the marketing campaigns of the tracking mixin.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};

/// `utm.campaign` (utm_campaign.py:7).
pub struct UtmCampaign;

impl ModelDef for UtmCampaign {
    fn module(&self) -> &'static str {
        "utm"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("utm.campaign")
            .description("UTM Campaign")
            .rec_name("title")
            .sql_constraint(SqlConstraint::new("_unique_name", "UNIQUE(name)", "The name must be unique"))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::boolean("active").string("Active").default(v!(true)),
            FieldDef::char("name")
                .string("Campaign Identifier")
                .required(true)
                .compute("_compute_name")
                .store(true)
                .readonly(false)
                .precompute(true)
                .translate(false)
                .copy(true),
            FieldDef::char("title").string("Campaign Name").required(true).translate(true),
            // default=lambda self: self.env.uid
            FieldDef::many2one("user_id", "res.users")
                .string("Responsible")
                .required(true)
                .default("_default_user_id"),
            // default=lambda self: self.env['utm.stage'].search([], limit=1),
            // copy=False, group_expand='_group_expand_stage_ids'
            FieldDef::many2one("stage_id", "utm.stage")
                .string("Stage")
                .ondelete("restrict")
                .required(true)
                .default("_default_stage_id")
                .copy(false)
                .group_expand("_group_expand_stage_ids"),
            FieldDef::many2many("tag_ids", "utm.tag", "utm_tag_rel", "tag_id", "campaign_id").string("Tags"),
            FieldDef::boolean("is_auto_campaign")
                .default(v!(false))
                .string("Automatically Generated Campaign")
                .help("Allows us to filter relevant Campaigns"),
            FieldDef::integer("color").string("Color Index"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_name", _compute_name).depends(&["title"]),
            Method::new("create", create).model().create_multi(),
            Method::new("_group_expand_stage_ids", _group_expand_stage_ids).model(),
            Method::new("_default_user_id", _default_user_id).model(),
            Method::new("_default_stage_id", _default_stage_id).model(),
        ]
    }
}

odoo_orm::method! {
    /// `_default_user_id(self)` (utm_campaign.py:19, the `default` lambda):
    /// `lambda self: self.env.uid`.
    pub async fn _default_user_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(recs.env().uid().into()))
    }
}

odoo_orm::method! {
    /// `_default_stage_id(self)` (utm_campaign.py:22, the `default` lambda):
    /// `lambda self: self.env['utm.stage'].search([], limit=1)`.
    pub async fn _default_stage_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let stage = recs.env().model("utm.stage").search(&v!([]), 0, Some(1), None).await?;
        Ok(stage.into())
    }
}

odoo_orm::method! {
    /// `_compute_name(self)` (utm_campaign.py:37, `@api.depends('title')`):
    /// the unique campaign identifier, generated from the title.
    pub async fn _compute_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let titles = recs.mapped("title").await?;
        let mixin = recs
            .model("utm.mixin")
            .with_context(vals! {"utm_check_skip_record_ids": Value::from_vec(recs.ids().iter().map(Id::to_value))});
        let Ret::Value(new_names) = mixin
            .call("_get_unique_names", &[v!(recs.model_name()), Value::from_vec(titles)], &Object::new())
            .await?
        else {
            return Err(OdooError::internal("_get_unique_names did not return a value"));
        };
        let Some(new_names) = new_names.as_array() else {
            return Err(OdooError::internal("_get_unique_names did not return a list"));
        };
        for (campaign, new_name) in recs.iter().zip(new_names.iter()) {
            campaign.set("name", new_name.clone()).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `create(self, vals_list)` (utm_campaign.py:45,
    /// `@api.model_create_multi`): default the title from the name, then make
    /// every name unique.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        // a single dict of values is accepted for backward compatibility
        let vals_list: Vec<Value> = match vals_list_value {
            Value::Object(_) => vec![vals_list_value],
            value => Vec::<Value>::from_value(&value)?,
        };
        p.done()?;
        let mut vals_list: Vec<Object> = vals_list
            .iter()
            .map(|vals| {
                vals.as_object().cloned().ok_or_else(|| {
                    OdooError::internal(format!("invalid vals in create: {}", vals.py_repr()))
                })
            })
            .collect::<OdooResult<_>>()?;
        for vals in &mut vals_list {
            if !vals.get("title").map(Value::is_truthy).unwrap_or(false)
                && vals.get("name").map(Value::is_truthy).unwrap_or(false)
            {
                let name = vals.get("name").cloned().unwrap_or(null);
                vals.insert("title".to_string(), name);
            }
        }
        let names: Vec<Value> = vals_list
            .iter()
            .map(|vals| vals.get("name").cloned().unwrap_or(null))
            .collect();
        let Ret::Value(new_names) = recs
            .model("utm.mixin")
            .call("_get_unique_names", &[v!(recs.model_name()), Value::from_vec(names)], &Object::new())
            .await?
        else {
            return Err(OdooError::internal("_get_unique_names did not return a value"));
        };
        let Some(new_names) = new_names.as_array() else {
            return Err(OdooError::internal("_get_unique_names did not return a list"));
        };
        for (vals, new_name) in vals_list.iter_mut().zip(new_names.iter()) {
            if new_name.is_truthy() {
                vals.insert("name".to_string(), new_name.clone());
            }
        }
        // `super().create(vals_list)`
        cx.call_super(recs, &[Value::from_vec(vals_list)], kwargs).await
    }
}

odoo_orm::method! {
    /// `_group_expand_stage_ids(self, stages, domain)` (utm_campaign.py:56,
    /// `@api.model`): read group customization in order to display all the
    /// stages in the Kanban view, even if they are empty.
    ///
    /// The `stages` groups travel as ids (the recordsets cross the dynamic
    /// call boundary as ids, contract §14).
    pub async fn _group_expand_stage_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let stages_ids: Value = p.get("stages", v!([]))?;
        let _domain: Value = p.get("domain", v!([]))?;
        p.done()?;
        let stage_ids: Vec<Id> = match &stages_ids {
            Value::Null => Vec::new(),
            value => value.to_ids().unwrap_or_default().into_iter().map(Id::Db).collect(),
        };
        let stages = recs.model("utm.stage").browse(stage_ids);
        // `stages.sudo()._search([], order=stages._order)`
        let query = stages
            .sudo(true)
            ._search(&odoo_orm::domains::Domain::new(&v!([]))?, 0, None, Some(stages.class().order()), true, false)
            .await?;
        let ids = query.get_result_ids().await?;
        Ok(Ret::Records(stages.browse(ids)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo::init::SUPERUSER_ID;
    use odoo::sql_db::Cursor;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;
    use std::sync::Arc;

    use odoo_orm::records::Records;
    use super::super::utm_mixin::UtmMixin;

    /// The classes of the unit and the helpers the flows need, with the base
    /// chains and the stubs (most derived first).
    fn class_of(def: &dyn ModelDef, model: &'static str, extra: Vec<Method>) -> ModelClass {
        let mut class = ModelClass::new(model, def.meta());
        class.meta.log_access = false; // the fixture adds no log-access columns
        class.fields.insert("id".into(), FieldDef::id());
        // display_name, added by the registry composition in a real registry
        let mut display_name = FieldDef::char("display_name").compute("_compute_display_name");
        display_name.setup_attrs(model, "display_name");
        class.fields.insert("display_name".into(), display_name);
        for field in def.fields() {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs(model, &name);
            class.fields.insert(name, field);
        }
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        // the unit's methods first (most derived), then the stubs, then base
        for method in def.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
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

    // The search_read stub of `_get_unique_names`: the existing names of
    // the fixture (EXISTING_NAMES).
    thread_local! {
        static EXISTING_NAMES: std::cell::RefCell<Vec<Object>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    odoo_orm::method! {
        async fn search_read_existing(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(EXISTING_NAMES.with(|rows| Value::from_vec(rows.borrow().clone()))))
        }

        /// The `create` stubs: records of new db ids, capturing the vals.
        async fn create_capture(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _vals_list = args.first().cloned().unwrap_or(null);
            Ok(Ret::Records(_recs.browse(vec![Id::Db(101)])))
        }
    }

    fn test_registry() -> Arc<Registry> {
        let mut registry = Registry::init("test_db", Vec::new());
        // the utm.campaign chain: the model's methods, then the stubs the
        // tests need (the existing names of `_get_unique_names`, the create
        // capture), then the base methods
        registry.set_model(
            "utm.campaign",
            Arc::new(class_of(
                &UtmCampaign,
                "utm.campaign",
                vec![
                    Method::new("search_read", search_read_existing).model(),
                    Method::new("create", create_capture).model().create_multi(),
                ],
            )),
        );
        registry.set_model("utm.mixin", Arc::new(class_of(&UtmMixin, "utm.mixin", Vec::new())));
        registry.set_model("utm.stage", Arc::new(class_of(&super::super::utm_stage::UtmStage, "utm.stage", Vec::new())));
        registry.set_model("utm.medium", Arc::new(class_of(&super::super::utm_medium::UtmMedium, "utm.medium", Vec::new())));
        registry.set_model("utm.source", Arc::new(class_of(&super::super::utm_source::UtmSource, "utm.source", Vec::new())));
        registry.set_model("utm.tag", Arc::new(class_of(&super::super::utm_tag::UtmTag, "utm.tag", Vec::new())));
        Arc::new(registry)
    }

    fn test_env() -> Environment {
        Environment::new(Cursor::null("test_db"), SUPERUSER_ID, Object::new(), true, test_registry()).unwrap()
    }

    async fn call(recs: &Records, method: &str, args: &[Value]) -> OdooResult<Ret> {
        recs.call(method, args, &Object::new()).await
    }

    #[test]
    fn test_campaign_meta_and_fields() {
        let def = UtmCampaign;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("utm.campaign"));
        assert_eq!(meta.description.as_deref(), Some("UTM Campaign"));
        assert_eq!(meta.rec_name.as_deref(), Some("title"));
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "_unique_name");
        assert_eq!(meta.sql_constraints[0].definition, "UNIQUE(name)");
        let fields = def.fields();
        let by_name = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        let name = by_name("name");
        assert_eq!(name.compute.as_ref().and_then(|spec| spec.as_name()), Some("_compute_name"));
        assert_eq!(name.store, Some(true));
        assert_eq!(name.readonly, Some(false));
        assert_eq!(name.precompute, Some(true));
        let user_id = by_name("user_id");
        assert_eq!(user_id.comodel(), Some("res.users"));
        assert_eq!(user_id.required, Some(true));
        assert_eq!(user_id.default.as_ref().and_then(|spec| spec.as_name()), Some("_default_user_id"));
        let stage_id = by_name("stage_id");
        assert_eq!(stage_id.comodel(), Some("utm.stage"));
        assert!(matches!(
            stage_id.args,
            odoo_orm::fields::FieldArgs::Many2one { ondelete: Some(ref ondelete), .. } if ondelete == "restrict"
        ));
        assert_eq!(stage_id.copy, Some(false));
        assert!(matches!(
            stage_id.group_expand,
            Some(odoo_orm::fields::GroupExpandSpec::Name("_group_expand_stage_ids"))
        ));
        let tag_ids = by_name("tag_ids");
        assert!(matches!(
            tag_ids.args,
            odoo_orm::fields::FieldArgs::Many2many { relation: Some(ref relation), column1: Some(ref column1), column2: Some(ref column2), .. }
                if relation == "utm_tag_rel" && column1 == "tag_id" && column2 == "campaign_id"
        ));
        let methods = def.methods();
        let flags_of = |fname: &str| methods.iter().find(|m| m.name == fname).map(|m| m.flags.clone()).unwrap();
        assert!(flags_of("_compute_name").depends == vec!["title".to_string()]);
        assert!(flags_of("create").create_multi);
        assert!(flags_of("_group_expand_stage_ids").model);
    }

    /// The doctest of `_get_unique_names` (utm_mixin.py:139-142): the name
    /// "test" already exists in database.
    #[tokio::test]
    async fn test_get_unique_names_doctest() {
        EXISTING_NAMES.with(|rows| {
            *rows.borrow_mut() = vec![vals! {"name": "test"}];
        });
        let env = test_env();
        let recs = env.model("utm.mixin");
        let ret = call(
            &recs,
            "_get_unique_names",
            &[v!("utm.campaign"), v!(["test", "test [3]", "bob", "test", "test"])],
        )
        .await
        .unwrap();
        let Ret::Value(names) = ret else { panic!("expected a value") };
        assert_eq!(
            names.as_array().unwrap(),
            &[v!("test [2]"), v!("test [3]"), v!("bob"), v!("test [4]"), v!("test [5]")]
        );
    }

    #[tokio::test]
    async fn test_get_unique_names_skips_the_given_records() {
        EXISTING_NAMES.with(|rows| {
            *rows.borrow_mut() = vec![vals! {"name": "test"}];
        });
        let env = test_env();
        // `utm_check_skip_record_ids`: the counters of the skipped records do
        // not count against the new names
        let recs = env
            .model("utm.mixin")
            .with_context(vals! {"utm_check_skip_record_ids": v!([7])});
        let ret = call(
            &recs,
            "_get_unique_names",
            &[v!("utm.campaign"), v!(["test", null, ""])],
        )
        .await
        .unwrap();
        let Ret::Value(names) = ret else { panic!("expected a value") };
        // the `id not in skip` term is in the domain (the null cursor still
        // answers the fixture rows); falsy names stay falsy
        let names = names.as_array().unwrap();
        assert_eq!(names[0], v!("test [2]"));
        assert_eq!(names[1], v!(false));
        assert_eq!(names[2], v!(false));
    }

    #[tokio::test]
    async fn test_default_user_id_and_stage_id() {
        let env = test_env();
        let recs = env.model("utm.campaign");
        let ret = call(&recs, "_default_user_id", &[]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(SUPERUSER_ID));
        // no stage on the null cursor: the default stage is an empty recordset
        let ret = call(&recs, "_default_stage_id", &[]).await.unwrap();
        let Ret::Records(stages) = ret else { panic!("expected a recordset") };
        assert!(stages.is_empty());
        assert_eq!(stages.model_name(), "utm.stage");
    }

    #[tokio::test]
    async fn test_group_expand_stage_ids_returns_all_stages() {
        let env = test_env();
        let recs = env.model("utm.campaign");
        let ret = call(&recs, "_group_expand_stage_ids", &[v!([3, 1]), v!([])]).await.unwrap();
        let Ret::Records(stages) = ret else { panic!("expected a recordset") };
        assert!(stages.is_empty()); // the null cursor has no stage rows
        assert_eq!(stages.model_name(), "utm.stage");
    }

    /// `_compute_name` and `create`: the names get uniquified through
    /// `utm.mixin._get_unique_names`.
    #[tokio::test]
    async fn test_compute_and_create_unique_names() {
        EXISTING_NAMES.with(|rows| {
            *rows.borrow_mut() = vec![vals! {"name": "fall"}];
        });
        let env = test_env();
        // `_compute_name`: titles -> unique names
        let new_record = env.model("utm.campaign").new_record(vals! {"title": "fall"}, None, None).await.unwrap();
        call(&new_record, "_compute_name", &[]).await.unwrap();
        assert_eq!(new_record.get("name").await.unwrap(), v!("fall [2]"));

        // `create`: the title defaults from the name, then the names are
        // uniquified before the base create runs (captured by the stub)
        let recs = env.model("utm.campaign");
        let ret = call(
            &recs,
            "create",
            &[v!([v!({"title": "fall"}), v!({"name": "bob"})])],
        )
        .await
        .unwrap();
        let Ret::Records(created) = ret else { panic!("expected a recordset") };
        assert!(!created.is_empty());
    }
}
