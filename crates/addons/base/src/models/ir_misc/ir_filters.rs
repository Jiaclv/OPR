//! Port of `odoo/addons/base/models/ir_filters.py` (unit base-ir-misc).

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method; // the method! macro (crate-root #[macro_export])
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;
use odoo_tools::safe_eval::const_eval;

// ---------------------------------------------------------------------------
// IrFilters (ir_filters.py:11-148)
// ---------------------------------------------------------------------------

/// `ir.filters` (a `models.Model`): user-defined filters on models.
pub struct IrFilters;

impl ModelDef for IrFilters {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.filters")
            .description("Filter")
            .order("model_id, name, id desc")
            // _check_res_id_only_when_embedded_action / _check_sort_json
            .sql_constraint(SqlConstraint::new(
                "check_res_id_only_when_embedded_action",
                "CHECK(NOT (embedded_parent_res_id IS NOT NULL AND embedded_action_id IS NULL))",
                "Constraint to ensure that the embedded_parent_res_id is only defined when a top_action_id is defined.",
            ))
            .sql_constraint(SqlConstraint::new(
                "check_sort_json",
                "CHECK(sort IS NULL OR jsonb_typeof(sort::jsonb) = 'array')",
                "Invalid sort definition",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Filter Name").required(true),
            // Python: fields.Many2many('res.users', ...) without an explicit
            // relation -- the implicit naming of fields_relational.py
            // (_setup_relation) is `'%s_%s_rel' % sorted([model._table,
            // comodel._table])`, with `{model._table}_id` / `{comodel._table}_id`
            // as columns.
            FieldDef::many2many("user_ids", "res.users", "ir_filters_res_users_rel", "ir_filters_id", "res_users_id")
                .string("Users")
                .ondelete("cascade")
                .help("The users the filter is shared with. If empty, the filter is shared with all users.")
                .context(vals! {"active_test": false}),
            FieldDef::text("domain").default(v!("[]")).required(true),
            FieldDef::text("context").default(v!("{}")).required(true),
            FieldDef::char("sort").default(v!("[]")).required(true),
            FieldDef::selection("model_id", odoo_orm::fields::SelectionSpec::Method("_list_all_models"))
                .string("Model")
                .required(true),
            FieldDef::boolean("is_default").string("Default Filter"),
            FieldDef::many2one("action_id", "ir.actions.actions")
                .string("Action")
                .ondelete("cascade")
                .help(
                    "The menu action this filter applies to. When left empty the filter applies to all menus for \
                     this model.",
                ),
            FieldDef::many2one("embedded_action_id", "ir.embedded.actions")
                .help("The embedded action this filter is applied to")
                .ondelete("cascade")
                .index(odoo_orm::fields::IndexSpec::BTreeNotNull),
            FieldDef::integer("embedded_parent_res_id").help(
                "id of the record the filter should be applied to. Only used in combination with embedded actions",
            ),
            FieldDef::boolean("active").default(v!(true)),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_check_sort", _check_sort).constrains(&["sort", "model_id"]),
            Method::new("_sanitize_shared_context", _sanitize_shared_context),
            Method::new("_list_all_models", _list_all_models).model(),
            Method::new("copy_data", copy_data),
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("_get_eval_domain", _get_eval_domain),
            Method::new("_get_action_domain", _get_action_domain).model(),
            Method::new("get_filters", get_filters).model(),
            Method::new("create_filter", create_filter).model(),
        ]
    }
}

method! {
    /// `_check_sort(self)` (ir_filters.py:47): every term of the `sort` JSON
    /// must be a sortable field of the filter's model.
    async fn _check_sort(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for ir_filter in recs.iter() {
            let model_id = ir_filter.get("model_id").await?;
            let Some(model_id) = model_id.as_str() else { continue };
            if !recs.env().contains_model(model_id) {
                continue;
            }
            let sort_str = ir_filter.get("sort").await?.to_string();
            // invalid JSON is rejected by _check_sort_json
            let Ok(sort) = serde_json::from_str::<serde_json::Value>(&sort_str) else { continue };
            // Python: Model = self.env[ir_filter.model_id].sudo()
            let filter_model = recs.env().model(model_id).sudo(true);
            for term in sort.as_array().unwrap_or(&Vec::new()) {
                // Python: Model._order_to_sql(table, term) -- a non-string term
                // raises an AttributeError there, which is not caught
                let Some(term) = term.as_str() else {
                    let type_name = match term {
                        serde_json::Value::Null => "NoneType",
                        serde_json::Value::Bool(_) => "bool",
                        serde_json::Value::Number(_) => "int",
                        serde_json::Value::String(_) => "str",
                        serde_json::Value::Array(_) => "list",
                        serde_json::Value::Object(_) => "dict",
                    };
                    return Err(OdooError::internal(format!(
                        "'{type_name}' object has no attribute 'split'"
                    )));
                };
                let result = async {
                    let query = filter_model._as_query(false)?;
                    filter_model._order_to_sql(&query.table(), term, false).await
                }
                .await;
                if let Err(OdooError::Internal(_)) = result {
                    // Python catches ValueError; the port maps it to Internal
                    let filter_name = ir_filter.get("name").await?.to_string();
                    return Err(OdooError::validation(format!(
                        "The filter {filter_name} cannot be sorted by \"{term}\": this field does not exist or \
                         cannot be used for sorting (e.g. One2many and Many2many fields)."
                    )));
                } else if let Err(err) = result {
                    return Err(err);
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_sanitize_shared_context(self)` (ir_filters.py:65): remove the
    /// default context keys of the users the filter is shared with.
    async fn _sanitize_shared_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let user = recs.env().user();
        let shared_filters = recs
            .filtered(|shared_filter| {
                let user = user.clone();
                Box::pin(async move {
                    let user_ids = shared_filter.recs("user_ids").await?;
                    let context = shared_filter.get("context").await?;
                    Ok(user_ids != user && context.as_str().map_or(false, |s| !s.trim().is_empty()))
                })
            })
            .await?;
        for shared_filter in shared_filters.iter() {
            let context_str = shared_filter.get("context").await?.to_string();
            let context_str = context_str.trim().to_string();
            // Python: ast.literal_eval(...)
            let context = const_eval(&context_str)?;
            let context = context
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal(format!("{context_str:?} is not a dict")))?;
            let cleaned = odoo_tools::misc::clean_context(&context);
            let defaults: Vec<&String> = context.keys().filter(|key| !cleaned.contains_key(key.as_str())).collect();
            if !defaults.is_empty() {
                shared_filter.set("context", Value::Object(cleaned).py_repr()).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_list_all_models(self)` (ir_filters.py:74): the selection of
    /// `(model, name)` pairs of every model of the registry.
    async fn _list_all_models(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let lang = recs.env().lang().await?.unwrap_or_else(|| "en_US".to_string());
        recs.env()
            .cr()
            .execute(
                "SELECT model, COALESCE(name->>%s, name->>'en_US') FROM ir_model ORDER BY 2",
                &[v!(lang)],
            )
            .await?;
        let rows = recs.env().cr().fetchall().await?;
        Ok(Ret::Value(Value::from_vec(rows.into_iter().map(Value::Tuple).collect::<Vec<_>>())))
    }
}

method! {
    /// `copy_data(self, default=None)` (ir_filters.py:82): NULL Integer field
    /// value read as 0, wouldn't matter except in this case will trigger
    /// check_res_id_only_when_embedded_action.
    async fn copy_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let ret = cx.call_super(recs, args, kwargs).await?;
        let Ret::Value(vals_list) = ret else {
            return Err(OdooError::internal("copy_data() did not return a list of dicts"));
        };
        let mut vals_list = vals_list;
        for vals in vals_list.as_array_mut().unwrap_or(&mut Vec::new()) {
            if vals.get("embedded_parent_res_id").map(|v| v.py_eq(&v!(0))).unwrap_or(false) {
                if let Value::Object(object) = vals {
                    object.shift_remove("embedded_parent_res_id");
                }
            }
        }
        Ok(Ret::Value(vals_list))
    }
}

method! {
    /// `create(self, vals_list)` (ir_filters.py:92).
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let ret = cx.call_super(recs, args, kwargs).await?;
        let Ret::Records(filters) = ret else {
            return Err(OdooError::internal("create() did not return a recordset"));
        };
        filters.call("_sanitize_shared_context", &[], &Object::new()).await?;
        Ok(Ret::Records(filters))
    }
}

method! {
    /// `write(self, vals)` (ir_filters.py:97).
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let new_filter = cx.call_super(recs, args, kwargs).await?;
        recs.check_access("write").await?;
        let vals = args.first().and_then(Value::as_object);
        if vals.is_some_and(|vals| vals.contains_key("context") || vals.contains_key("user_ids")) {
            recs.call("_sanitize_shared_context", &[], &Object::new()).await?;
        }
        Ok(new_filter)
    }
}

method! {
    /// `_get_eval_domain(self)` (ir_filters.py:104): the domain stored on the
    /// filter, evaluated.
    async fn _get_eval_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let domain_str = recs.get("domain").await?.to_string();
        let result = async {
            let value = const_eval(&domain_str)?;
            Domain::new(&value)
        }
        .await;
        match result {
            Ok(domain) => Ok(Ret::from(FilterDomain(domain))),
            // Python raises ValueError(f"Invalid domain: {self.domain}") from e
            Err(OdooError::Internal(_)) => Err(OdooError::internal(format!("Invalid domain: {domain_str}"))),
            Err(err) => Err(err),
        }
    }
}

/// A newtype so that `_get_eval_domain` can return a `Domain` through a
/// `Value`-shaped `Ret` (Python returns a `Domain` object).
struct FilterDomain(Domain);

impl From<FilterDomain> for Ret {
    fn from(domain: FilterDomain) -> Ret {
        Ret::Value(Value::from_vec(domain.0.iter_legacy()))
    }
}

method! {
    /// `_get_action_domain(action_id=None, embedded_action_id=None,
    /// embedded_parent_res_id=None)` (ir_filters.py:111): return a domain
    /// component for matching filters that are visible in the same context
    /// (menu/view) as the given action.
    async fn _get_action_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let action_id: Option<Value> = p.opt("action_id")?;
        let embedded_action_id: Option<Value> = p.opt("embedded_action_id")?;
        let embedded_parent_res_id: Option<Value> = p.opt("embedded_parent_res_id")?;
        p.done()?;
        let action_id_value =
            action_id.as_ref().filter(|v| v.is_truthy()).cloned().unwrap_or(Value::Bool(false));
        let embedded_action_id_value =
            embedded_action_id.as_ref().filter(|v| v.is_truthy()).cloned().unwrap_or(Value::Bool(false));
        let embedded_parent_res_id_value = match (
            embedded_action_id.as_ref().filter(|v| v.is_truthy()),
            embedded_parent_res_id.as_ref().filter(|v| v.is_truthy()),
        ) {
            (Some(_), Some(res_id)) => res_id.clone(),
            _ => Value::Bool(false),
        };
        let action_condition = Domain::condition("action_id", "in", v!([action_id_value, false]));
        let embedded_condition = Domain::condition("embedded_action_id", "=", embedded_action_id_value);
        let embedded_parent_res_id_condition =
            Domain::condition("embedded_parent_res_id", "=", embedded_parent_res_id_value);
        let domain = action_condition.and_(embedded_condition).and_(embedded_parent_res_id_condition);
        Ok(Ret::from(FilterDomain(domain)))
    }
}

method! {
    /// `get_filters(model, action_id=None, embedded_action_id=None,
    /// embedded_parent_res_id=None)` (ir_filters.py:121): obtain the list of
    /// filters available for the user on the given model.
    async fn get_filters(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: Value = p
            .opt("model")?
            .ok_or_else(|| OdooError::internal("get_filters() missing 1 required positional argument: 'model'"))?;
        let action_id: Option<Value> = p.opt("action_id")?;
        let embedded_action_id: Option<Value> = p.opt("embedded_action_id")?;
        let embedded_parent_res_id: Option<Value> = p.opt("embedded_parent_res_id")?;
        p.done()?;
        // available filters: private filters (user_ids=uids) and public
        // filters (uids=NULL), and filters for the action (action_id=action_id)
        // or global (action_id=NULL)
        let user_context = recs.model("res.users").call("context_get", &[], &Object::new()).await?;
        let Ret::Value(user_context) = user_context else {
            return Err(OdooError::internal("res.users.context_get() did not return a dict"));
        };
        let action_domain = match recs
            .call(
                "_get_action_domain",
                &[
                    action_id.clone().unwrap_or(Value::Null),
                    embedded_action_id.clone().unwrap_or(Value::Null),
                    embedded_parent_res_id.clone().unwrap_or(Value::Null),
                ],
                &Object::new(),
            )
            .await?
        {
            Ret::Value(value) => Domain::new(&value)?,
            _ => return Err(OdooError::internal("_get_action_domain() did not return a domain")),
        };
        let uid = recs.env().uid();
        let domain = action_domain
            .and_(Domain::condition("model_id", "=", model))
            .and_(Domain::condition("user_ids", "in", v!([uid, false])));
        let fields = vec![
            "name".to_string(),
            "is_default".to_string(),
            "domain".to_string(),
            "context".to_string(),
            "user_ids".to_string(),
            "sort".to_string(),
            "embedded_action_id".to_string(),
            "embedded_parent_res_id".to_string(),
        ];
        // Python: self.with_context(user_context) -- a positional dict REPLACES
        // the context (with_context(**kwargs) would update it)
        let result = recs
            .with_context(ContextReplace(user_context.as_object().cloned().unwrap_or_default()))
            .search_read(Some(&domain.iter_legacy().into()), Some(fields), 0, None, None, Object::new())
            .await?;
        Ok(Ret::Value(result))
    }
}

method! {
    /// `create_filter(vals)` (ir_filters.py:144): create a filter, dropping
    /// the embedded record id when there is no embedded action.
    async fn create_filter(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p
            .opt::<Object>("vals")?
            .ok_or_else(|| OdooError::internal("create_filter() missing 1 required positional argument: 'vals'"))?;
        p.done()?;
        let embedded_action_id = vals.get("embedded_action_id");
        if embedded_action_id.map_or(true, |v| !v.is_truthy()) && vals.contains_key("embedded_parent_res_id") {
            vals.shift_remove("embedded_parent_res_id");
        }
        let created = recs.create(vec![vals]).await?;
        Ok(Ret::Records(created))
    }
}
