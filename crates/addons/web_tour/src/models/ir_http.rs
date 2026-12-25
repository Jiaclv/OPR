//! Port of `odoo/addons/web_tour/models/ir_http.py` (11 lines),
//! `res_users.py` (18 lines) and `tour.py` (111 lines) (unit
//! web_tour-mdl-ir_http): the `ir.http` session_info extension, the
//! `res.users` onboarding flag, and the `web_tour.tour` /
//! `web_tour.tour.step` models.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};

// ---------------------------------------------------------------------------
// ir_http.py
// ---------------------------------------------------------------------------

/// `ir.http` (ir_http.py:4, a `models.AbstractModel`): the `_inherit =
/// 'ir.http'` extension adding the tour state to the session info. The
/// `session_info` implementation itself is the `web` addon (unit web-ir-http).
pub struct IrHttp;

impl ModelDef for IrHttp {
    fn module(&self) -> &'static str {
        "web_tour"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'ir.http'`, no `_name`: a pure extension.
        ModelMeta::extending(&["ir.http"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("session_info", session_info)]
    }
}

odoo_orm::method! {
    /// `session_info(self)` (ir_http.py:7): the session info of the base
    /// implementation plus the tour state of the user.
    pub async fn session_info(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Ret::Value(mut result) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("session_info did not return a dict"));
        };
        result.insert(
            "tour_enabled".to_string(),
            recs.env().user().get("tour_enabled").await?,
        );
        result.insert(
            "current_tour".to_string(),
            match recs.model("web_tour.tour").call("get_current_tour", &[], &Object::new()).await? {
                Ret::Value(value) => value,
                Ret::None => null,
                Ret::Records(_) => {
                    return Err(OdooError::internal("get_current_tour did not return a value"))
                }
            },
        );
        Ok(Ret::Value(result))
    }
}

// ---------------------------------------------------------------------------
// res_users.py
// ---------------------------------------------------------------------------

/// `res.users` (res_users.py:4): the `_inherit = "res.users"` extension with
/// the onboarding tour flag.
pub struct ResUsers;

impl ModelDef for ResUsers {
    fn module(&self) -> &'static str {
        "web_tour"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = "res.users"`, no `_name`: a pure extension.
        ModelMeta::extending(&["res.users"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::boolean("tour_enabled")
            .compute("_compute_tour_enabled")
            .store(true)
            .readonly(false)
            .string("Onboarding")]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_tour_enabled", _compute_tour_enabled).depends(&["create_date"]),
            Method::new("switch_tour_enabled", switch_tour_enabled).model(),
        ]
    }
}

/// `modules.module.current_test` (res_users.py:13): the flag the test
/// framework sets while it runs tests (`odoo/modules/module.py`). The port has
/// no test runner yet — the flag is read there (see `odoo/src/netsvc.rs`,
/// which carries the same todo).
fn current_test() -> bool {
    todo!("TODO(port): res_users.py:13 uses modules.module.current_test (unit modules)")
}

odoo_orm::method! {
    /// `_compute_tour_enabled(self)` (res_users.py:10,
    /// `@api.depends("create_date")`): the onboarding tour runs for admins
    /// when the database has no demo module and no test is running.
    pub async fn _compute_tour_enabled(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Ret::Value(demo_modules_count) = recs
            .model("ir.module.module")
            .sudo(true)
            .call("search_count", &[v!([v!(["demo", "=", true])])], &Object::new())
            .await?
        else {
            return Err(OdooError::internal("search_count did not return a value"));
        };
        let no_demo_modules = demo_modules_count.to_i64() == Some(0);
        for user in recs.iter() {
            let Ret::Value(is_admin) = user.call("_is_admin", &[], &Object::new()).await? else {
                return Err(OdooError::internal("_is_admin did not return a value"));
            };
            let tour_enabled = is_admin.is_truthy() && no_demo_modules && !current_test();
            user.set("tour_enabled", tour_enabled).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `switch_tour_enabled(self, val)` (res_users.py:16, `@api.model`):
    /// enable or disable the onboarding tour for the current user.
    pub async fn switch_tour_enabled(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let val: Value = p.get("val", Value::Null)?;
        p.done()?;
        recs.env().user().sudo(true).set("tour_enabled", val).await?;
        Ok(Ret::Value(recs.env().user().get("tour_enabled").await?))
    }
}

// ---------------------------------------------------------------------------
// tour.py
// ---------------------------------------------------------------------------

/// `web_tour.tour` (tour.py:5): the onboarding tours.
pub struct WebTourTour;

impl ModelDef for WebTourTour {
    fn module(&self) -> &'static str {
        "web_tour"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("web_tour.tour")
            .description("Tour")
            .order("sequence, name, id")
            .sql_constraint(SqlConstraint::new(
                "_uniq_name",
                "unique(name)",
                "A tour already exists with this name . Tour's name must be unique!",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true),
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::one2many("step_ids", "web_tour.tour.step", "tour_id"),
            FieldDef::char("url").string("Starting URL").default(v!("/odoo")),
            FieldDef::char("sharing_url").compute("_compute_sharing_url").string("Sharing URL"),
            FieldDef::html("rainbow_man_message")
                .default(v!("<b>Good job!</b> You went through all steps of this tour."))
                .translate(true),
            FieldDef::integer("sequence").default(v!(1000)),
            FieldDef::boolean("custom").string("Custom"),
            // `fields.Many2many("res.users")`: the implicit relation names,
            // computed by the Python field at import time
            FieldDef::many2many(
                "user_consumed_ids",
                "res.users",
                "web_tour_tour_res_users_rel",
                "web_tour_tour_id",
                "res_users_id",
            ),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_sharing_url", _compute_sharing_url).depends(&["name"]),
            Method::new("consume", consume).model(),
            Method::new("get_current_tour", get_current_tour).model(),
            Method::new("get_tour_json_by_name", get_tour_json_by_name).model(),
            Method::new("_get_tour_json", _get_tour_json),
            Method::new("export_js_file", export_js_file),
        ]
    }
}

odoo_orm::method! {
    /// `_compute_sharing_url(self)` (tour.py:26, `@api.depends("name")`).
    pub async fn _compute_sharing_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for tour in recs.iter() {
            let Ret::Value(base_url) = tour.call("get_base_url", &[], &Object::new()).await? else {
                return Err(OdooError::internal("get_base_url did not return a value"));
            };
            let name = tour.get("name").await?.to_string();
            tour.set("sharing_url", format!("{}/odoo?tour={name}", base_url.to_string())).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `consume(self, tourName)` (tour.py:31, `@api.model`): mark the tour as
    /// consumed by the current user, then return the tour to run.
    pub async fn consume(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tour_name: Value = p.get("tourName", Value::Null)?;
        p.done()?;
        let user = recs.env().user();
        if !user.is_empty() {
            let Ret::Value(is_internal) = user.call("_is_internal", &[], &Object::new()).await? else {
                return Err(OdooError::internal("_is_internal did not return a value"));
            };
            if is_internal.is_truthy() {
                let tour_id = recs
                    .search(&v!([v!(["name", "=", tour_name])]), 0, None, None)
                    .await?;
                if !tour_id.is_empty() {
                    let user_id = user.id()?.to_value();
                    // [Command.link(user.id)]
                    tour_id
                        .sudo(true)
                        .set("user_consumed_ids", v!([v!([Command::Link.code(), user_id])]))
                        .await?;
                }
            }
        }
        match recs.call("get_current_tour", &[], &Object::new()).await? {
            Ret::Value(value) => Ok(Ret::Value(value)),
            ret => Ok(ret),
        }
    }
}

odoo_orm::method! {
    /// `get_current_tour(self)` (tour.py:39, `@api.model`): the JSON of the
    /// tour the current user has to run, `False` when there is none (and
    /// `None` when the user may not run tours at all).
    pub async fn get_current_tour(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let user = recs.env().user();
        if !user.is_empty() {
            let tour_enabled = user.get("tour_enabled").await?;
            let Ret::Value(is_internal) = user.call("_is_internal", &[], &Object::new()).await? else {
                return Err(OdooError::internal("_is_internal did not return a value"));
            };
            if tour_enabled.is_truthy() && is_internal.is_truthy() {
                let user_id = user.id()?.to_value();
                let tours_to_run = recs
                    .search(
                        &v!([v!(["custom", "=", false]), v!(["user_consumed_ids", "not in", user_id])]),
                        0,
                        None,
                        None,
                    )
                    .await?;
                // `bool(tours_to_run[:1]) and tours_to_run[:1]._get_tour_json()`
                let first = tours_to_run.slice(0, Some(1));
                if !first.is_empty() {
                    return match first.call("_get_tour_json", &[], &Object::new()).await? {
                        Ret::Value(json) => Ok(Ret::Value(json)),
                        _ => Err(OdooError::internal("_get_tour_json did not return a value")),
                    };
                }
                return Ok(Ret::Value(v!(false)));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `get_tour_json_by_name(self, tour_name)` (tour.py:45, `@api.model`).
    pub async fn get_tour_json_by_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tour_name: Value = p.get("tour_name", Value::Null)?;
        p.done()?;
        let tour_id = recs.search(&v!([v!(["name", "=", tour_name])]), 0, None, None).await?;
        if tour_id.is_empty() {
            return Ok(Ret::Value(v!(false)));
        }
        match tour_id.call("_get_tour_json", &[], &Object::new()).await? {
            Ret::Value(json) => Ok(Ret::Value(json)),
            _ => Err(OdooError::internal("_get_tour_json did not return a value")),
        }
    }
}

odoo_orm::method! {
    /// `_get_tour_json(self)` (tour.py:49): the tour as the JSON dict the web
    /// client consumes (`name`, `url`, `custom`, `steps`,
    /// `rainbowManMessage`).
    pub async fn _get_tour_json(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // `self.read(fields={"name", "url", "custom"})[0]` — a Python set in
        // the source; the port reads the fields in the order written there.
        let ret = recs
            .call(
                "read",
                &[],
                &vals! {"fields": v!(["name", "url", "custom"])},
            )
            .await?;
        let Ret::Value(read) = ret else {
            return Err(OdooError::internal("read did not return a value"));
        };
        let Some(rows) = read.as_array() else {
            return Err(OdooError::internal("read did not return a list"));
        };
        let Some(row) = rows.first() else {
            return Err(OdooError::internal("read returned no row"));
        };
        let Some(row) = row.as_object() else {
            return Err(OdooError::internal("read did not return dicts"));
        };
        let mut tour_json = row.clone();
        tour_json.shift_remove("id");
        let steps = recs.recs("step_ids").await?.call("get_steps_json", &[], &Object::new()).await?;
        let steps = match steps {
            Ret::Value(steps) => steps,
            Ret::None => null,
            Ret::Records(_) => return Err(OdooError::internal("get_steps_json did not return a value")),
        };
        tour_json.insert("steps".to_string(), steps);
        tour_json.insert(
            "rainbowManMessage".to_string(),
            recs.get("rainbow_man_message").await?,
        );
        Ok(Ret::Value(Value::Object(tour_json)))
    }
}

odoo_orm::method! {
    /// `export_js_file(self)` (tour.py:61): export the tour as the JavaScript
    /// file of a `web_tour.tours` registry entry, attached for download.
    pub async fn export_js_file(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let name = recs.get("name").await?.to_string();
        let Ret::Value(steps) = recs.recs("step_ids").await?.call("get_steps_json", &[], &Object::new()).await? else {
            return Err(OdooError::internal("get_steps_json did not return a value"));
        };
        // `json.dumps(steps, indent=4)`
        let steps_json = json_dumps_indent4(&steps.to_json())?;
        let js_content = format!(
            "import {{ registry }} from '@web/core/registry';\n\
             \n\
             registry.category(\"web_tour.tours\").add(\"{name}\", {{\n\
             \x20   steps: () => {steps_json}\n\
             }})"
        );

        let attachment_id = recs
            .model("ir.attachment")
            .call(
                "create",
                &[v!(v!({
                    "raw": Value::binary(js_content.into_bytes()),
                    "name": format!("{name}.js"),
                    "mimetype": "application/javascript",
                    "res_model": "web_tour.tour",
                    "res_id": recs.id()?.to_value(),
                }))],
                &Object::new(),
            )
            .await?;
        let Ret::Records(attachment_id) = attachment_id else {
            return Err(OdooError::internal("create did not return a recordset"));
        };
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_url",
            "url": format!("/web/content/{}?download=true", attachment_id.id()?.to_value()),
        })))
    }
}

/// `json.dumps(value, indent=4)`: the pretty form with the 4-space indent
/// Python uses here (the scalars go through `serde_json::to_string` for the
/// escaping; the containers are emitted by hand, `serde` itself is not a
/// dependency of this crate). Deviation: Python escapes non-ASCII
/// (`ensure_ascii`), the port keeps it — both are the same JSON value.
fn json_dumps_indent4(value: &serde_json::Value) -> OdooResult<String> {
    json_dumps_at(value, 0)
}

/// `json.dumps` at the given indentation depth.
fn json_dumps_at(value: &serde_json::Value, depth: usize) -> OdooResult<String> {
    let pad = |level: usize| "    ".repeat(level);
    match value {
        serde_json::Value::Object(map) => {
            if map.is_empty() {
                return Ok("{}".to_string());
            }
            let items = map
                .iter()
                .map(|(key, item)| {
                    let key = serde_json::to_string(key)
                        .map_err(|e| OdooError::internal(format!("cannot serialize JSON key: {e}")))?;
                    Ok(format!("{}{key}: {}", pad(depth + 1), json_dumps_at(item, depth + 1)?))
                })
                .collect::<OdooResult<Vec<_>>>()?;
            Ok(format!("{{\n{}\n{}}}", items.join(",\n"), pad(depth)))
        }
        serde_json::Value::Array(items) => {
            if items.is_empty() {
                return Ok("[]".to_string());
            }
            let items = items
                .iter()
                .map(|item| Ok(format!("{}{}", pad(depth + 1), json_dumps_at(item, depth + 1)?)))
                .collect::<OdooResult<Vec<_>>>()?;
            Ok(format!("[\n{}\n{}]", items.join(",\n"), pad(depth)))
        }
        scalar => serde_json::to_string(scalar)
            .map_err(|e| OdooError::internal(format!("cannot serialize JSON: {e}"))),
    }
}

/// `web_tour.tour.step` (tour.py:82): one step of a tour.
pub struct WebTourTourStep;

impl ModelDef for WebTourTourStep {
    fn module(&self) -> &'static str {
        "web_tour"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("web_tour.tour.step").description("Tour's step").order("sequence, id")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("trigger").required(true),
            FieldDef::char("content"),
            FieldDef::selection(
                "tooltip_position",
                SelectionSpec::Static(vec![
                    ("bottom".to_string(), "Bottom".to_string()),
                    ("top".to_string(), "Top".to_string()),
                    ("right".to_string(), "Right".to_string()),
                    ("left".to_string(), "left".to_string()),
                ]),
            )
            .default(v!("bottom")),
            FieldDef::many2one("tour_id", "web_tour.tour").required(true).index(true).ondelete("cascade"),
            FieldDef::char("run"),
            FieldDef::integer("sequence"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("get_steps_json", get_steps_json)]
    }
}

odoo_orm::method! {
    /// `get_steps_json(self)` (tour.py:99): the steps as the JSON dicts the
    /// web client consumes — `tooltip_position` renamed to `tooltipPosition`,
    /// and no `content` key when it is empty.
    pub async fn get_steps_json(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ret = recs
            .call(
                "read",
                &[],
                &vals! {"fields": v!(["trigger", "content", "run", "tooltip_position"])},
            )
            .await?;
        let Ret::Value(read) = ret else {
            return Err(OdooError::internal("read did not return a value"));
        };
        let Some(rows) = read.as_array() else {
            return Err(OdooError::internal("read did not return a list"));
        };
        let mut steps = Vec::new();
        for row in rows {
            let Some(step) = row.as_object() else {
                return Err(OdooError::internal("read did not return dicts"));
            };
            let mut step = step.clone();
            step.shift_remove("id");
            let tooltip_position = step.get("tooltip_position").cloned().unwrap_or(null);
            step.insert("tooltipPosition".to_string(), tooltip_position);
            step.shift_remove("tooltip_position");
            if !step.get("content").map(Value::is_truthy).unwrap_or(false) {
                step.shift_remove("content");
            }
            steps.push(Value::Object(step));
        }
        Ok(Ret::Value(Value::from_vec(steps)))
    }
}

/// The classes of this unit file, in the order of the Python files (ir_http,
/// res_users, then tour), for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrHttp), Arc::new(ResUsers), Arc::new(WebTourTour), Arc::new(WebTourTourStep)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo::init::SUPERUSER_ID;
    use odoo::sql_db::Cursor;
    use odoo_orm::environments::Environment;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    // The canned rows the `read` stubs answer (set per test, read at call
    // time): the tour rows and the step rows.
    thread_local! {
        static TOUR_READ_ROWS: std::cell::RefCell<Vec<Object>> = const { std::cell::RefCell::new(Vec::new()) };
        static STEP_READ_ROWS: std::cell::RefCell<Vec<Object>> = const { std::cell::RefCell::new(Vec::new()) };
        static ATTACHMENT_VALS: std::sync::Mutex<Object> = std::sync::Mutex::new(Object::new());
    }

    fn set_tour_rows(rows: Vec<Object>) {
        TOUR_READ_ROWS.with(|slot| *slot.borrow_mut() = rows);
    }

    fn set_step_rows(rows: Vec<Object>) {
        STEP_READ_ROWS.with(|slot| *slot.borrow_mut() = rows);
    }

    odoo_orm::method! {
        /// The canned `read` of web_tour.tour.
        async fn read_tour_rows(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(TOUR_READ_ROWS.with(|rows| Value::from_vec(rows.borrow().clone()))))
        }

        /// The canned `read` of web_tour.tour.step.
        async fn read_step_rows(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(STEP_READ_ROWS.with(|rows| Value::from_vec(rows.borrow().clone()))))
        }

        /// A `get_base_url` stub answering a fixed base URL.
        async fn base_url_stub(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!("http://localhost:8069")))
        }

        /// The base `session_info` of the fixture.
        async fn base_session_info(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!({"uid": 1, "db": "test_db"})))
        }

        /// `_is_admin` / `_is_internal` stubs answering `true`.
        async fn is_admin_true(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!(true)))
        }

        async fn is_internal_true(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!(true)))
        }

        /// The ir.attachment `create` stub: a record of id 42, capturing the vals.
        async fn attachment_create(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            if let Some(Value::Object(vals)) = args.first() {
                ATTACHMENT_VALS.with(|slot| *slot.lock().unwrap() = vals.clone());
            }
            Ok(Ret::Records(_recs.browse(vec![Id::Db(42)])))
        }

        /// The ir.module.module `search_count` stub: 0 demo modules.
        async fn search_count_zero(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!(0)))
        }
    }

    /// A registry with the tour models, `res.users` (with the web_tour
    /// extension fields) and the ir.http / ir.attachment / ir.module.module
    /// helpers the flows need. The stubs sit at the head of their chains
    /// (most derived first), the base methods follow.
    fn test_registry() -> Arc<Registry> {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("web_tour.tour", Arc::new(tour_class()));
        registry.set_model("web_tour.tour.step", Arc::new(step_class()));

        // res.users with the extension fields, methods and helper stubs
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.meta.log_access = false; // the fixture adds no log-access columns
        users.fields.insert("id".into(), FieldDef::id());
        install_fields(&mut users, "res.users", ResUsers.fields());
        let mut chains = chains_of(ResUsers.methods());
        for method in [
            Method::new("_is_admin", is_admin_true),
            Method::new("_is_internal", is_internal_true),
        ] {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        install_chains(&mut users, chains);
        registry.set_model("res.users", Arc::new(users));

        // ir.http: the chain is the web_tour extension first, then the base
        let mut ir_http = ModelClass::new("ir.http", ModelMeta::new("ir.http").abstract_());
        ir_http.fields.insert("id".into(), FieldDef::id());
        let mut chains = chains_of(vec![Method::new("session_info", session_info)]);
        chains
            .entry("session_info".to_string())
            .or_default()
            .push(Method::new("session_info", base_session_info));
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        install_chains(&mut ir_http, chains);
        registry.set_model("ir.http", Arc::new(ir_http));

        // ir.attachment: the create stub
        let mut attachment = ModelClass::new("ir.attachment", ModelMeta::new("ir.attachment"));
        attachment.fields.insert("id".into(), FieldDef::id());
        let mut chains = chains_of(vec![Method::new("create", attachment_create).model()]);
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        install_chains(&mut attachment, chains);
        registry.set_model("ir.attachment", Arc::new(attachment));

        // ir.module.module: the search_count stub
        let mut module = ModelClass::new("ir.module.module", ModelMeta::new("ir.module.module"));
        module.fields.insert("id".into(), FieldDef::id());
        module.fields.insert("demo".into(), FieldDef::boolean("demo").store(true));
        let mut chains = chains_of(vec![Method::new("search_count", search_count_zero).model()]);
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        install_chains(&mut module, chains);
        registry.set_model("ir.module.module", Arc::new(module));

        Arc::new(registry)
    }

    /// The web_tour.tour class from the `ModelDef`, with the base chains.
    fn tour_class() -> ModelClass {
        class_of(WebTourTour, "web_tour.tour", WebTourTour.meta())
    }

    /// The web_tour.tour.step class from the `ModelDef`, with the base chains.
    fn step_class() -> ModelClass {
        class_of(WebTourTourStep, "web_tour.tour.step", WebTourTourStep.meta())
    }

    fn class_of(def: impl ModelDef, model: &'static str, meta: ModelMeta) -> ModelClass {
        let mut class = ModelClass::new(model, meta);
        class.meta.log_access = false; // the fixture adds no log-access columns
        class.fields.insert("id".into(), FieldDef::id());
        install_fields(&mut class, model, def.fields());
        let mut chains = chains_of(odoo_orm::models::base_model_methods());
        for method in def.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        install_chains(&mut class, chains);
        class
    }

    fn install_fields(class: &mut ModelClass, model: &str, fields: Vec<FieldDef>) {
        for field in fields {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs(model, &name);
            class.fields.insert(name, field);
        }
    }

    /// Group the methods by name (the composition's chain building).
    fn chains_of(methods: Vec<Method>) -> std::collections::HashMap<String, Vec<Method>> {
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in methods {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        chains
    }

    /// Install the chains on a class (most derived first: the extension's
    /// methods come before the base model ones).
    fn install_chains(class: &mut ModelClass, chains: std::collections::HashMap<String, Vec<Method>>) {
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods)));
        }
    }

    /// Install a method at the head of a chain of a model (before the env
    /// holds the registry: the Arc must still be uniquely owned).
    fn install_method(registry: &mut Arc<Registry>, model: &str, method: Method) {
        let registry = Arc::get_mut(registry).expect("the registry must be uniquely owned when installing a stub");
        let class = Arc::make_mut(registry.models.get_mut(model).expect("model registered"));
        let name = method.name.to_string();
        let mut chain = Vec::new();
        if let Some(existing) = class.methods.get(&name) {
            chain.extend(existing.0.iter().map(|m| (**m).clone()));
        }
        chain.insert(0, method);
        class.methods.insert(name, Arc::new(odoo_orm::model_class::MethodChain::from_methods(chain)));
    }

    /// The environment on the null cursor: the statements succeed and the
    /// selects return no rows, so the control flow runs without a database.
    fn env_of(registry: Arc<Registry>) -> Environment {
        Environment::new(Cursor::null("test_db"), SUPERUSER_ID, Object::new(), true, registry).unwrap()
    }

    fn test_env() -> Environment {
        env_of(test_registry())
    }

    fn tour_recs(env: &Environment, ids: &[i64]) -> Records {
        env.model("web_tour.tour").browse(ids.iter().map(|id| Id::Db(*id)).collect::<Vec<_>>())
    }

    async fn call(recs: &Records, method: &str, args: &[Value]) -> OdooResult<Ret> {
        recs.call(method, args, &Object::new()).await
    }

    /// Put a value straight into the field cache (the fixture-side stand-in
    /// for a value read from the database).
    async fn seed(env: &Environment, recs: &Records, fname: &str, value: Value) {
        let field = recs.class().get_field(fname).unwrap();
        env.cache().set(recs, field, value, false).await.unwrap();
    }

    // -- defs / metas / registration -----------------------------------------

    #[test]
    fn test_defs_order_and_metas() {
        let defs = defs();
        assert_eq!(defs.len(), 4);
        // ir_http.py: the pure ir.http extension
        let meta = defs[0].meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.http".to_string()]);
        // res_users.py: the pure res.users extension
        let meta = defs[1].meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.users".to_string()]);
        // tour.py: the defining classes
        let meta = defs[2].meta();
        assert_eq!(meta.name.as_deref(), Some("web_tour.tour"));
        assert_eq!(meta.description.as_deref(), Some("Tour"));
        assert_eq!(meta.order.as_deref(), Some("sequence, name, id"));
        assert_eq!(meta.sql_constraints.len(), 1);
        let constraint = &meta.sql_constraints[0];
        assert_eq!(constraint.name, "_uniq_name");
        assert_eq!(constraint.definition, "unique(name)");
        assert_eq!(constraint.message, "A tour already exists with this name . Tour's name must be unique!");
        let meta = defs[3].meta();
        assert_eq!(meta.name.as_deref(), Some("web_tour.tour.step"));
        assert_eq!(meta.description.as_deref(), Some("Tour's step"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = WebTourTour.fields();
        let by_name = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        assert_eq!(by_name("name").required, Some(true));
        assert!(matches!(by_name("active").args, odoo_orm::fields::FieldArgs::None));
        let step_ids = by_name("step_ids");
        assert_eq!(step_ids.comodel(), Some("web_tour.tour.step"));
        let url = by_name("url");
        assert_eq!(url.string.as_deref(), Some("Starting URL"));
        let sharing_url = by_name("sharing_url");
        assert_eq!(sharing_url.compute.as_ref().and_then(|spec| spec.as_name()), Some("_compute_sharing_url"));
        let rainbow = by_name("rainbow_man_message");
        assert_eq!(rainbow.ty.python_name(), "html");
        let sequence = by_name("sequence");
        assert_eq!(sequence.ty.python_name(), "integer");
        let user_consumed = by_name("user_consumed_ids");
        assert_eq!(user_consumed.comodel(), Some("res.users"));
        assert!(matches!(
            user_consumed.args,
            odoo_orm::fields::FieldArgs::Many2many {
                relation: Some(ref relation), column1: Some(ref column1), column2: Some(ref column2), ..
            }
                if relation == "web_tour_tour_res_users_rel" && column1 == "web_tour_tour_id" && column2 == "res_users_id"
        ));

        let fields = WebTourTourStep.fields();
        let by_name = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        assert_eq!(by_name("trigger").required, Some(true));
        let tooltip = by_name("tooltip_position");
        assert!(matches!(
            tooltip.args,
            odoo_orm::fields::FieldArgs::Selection { selection: Some(odoo_orm::fields::SelectionSpec::Static(ref items)), .. }
                if items.len() == 4 && items[0] == ("bottom".to_string(), "Bottom".to_string())
        ));
        let tour_id = by_name("tour_id");
        assert_eq!(tour_id.comodel(), Some("web_tour.tour"));
        assert_eq!(tour_id.required, Some(true));
        assert_eq!(tour_id.index, Some(odoo_orm::fields::IndexSpec::BTree));

        let mut users_fields = ResUsers.fields();
        let tour_enabled = users_fields.remove(0);
        assert_eq!(tour_enabled.name, "tour_enabled");
        assert_eq!(tour_enabled.compute.as_ref().and_then(|spec| spec.as_name()), Some("_compute_tour_enabled"));
        assert_eq!(tour_enabled.store, Some(true));
        assert_eq!(tour_enabled.readonly, Some(false));
        assert_eq!(tour_enabled.string.as_deref(), Some("Onboarding"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = WebTourTour.methods();
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        assert!(flags_of("_compute_sharing_url").depends == vec!["name".to_string()]);
        assert!(flags_of("consume").model);
        assert!(flags_of("get_current_tour").model);
        assert!(flags_of("get_tour_json_by_name").model);
        assert!(!flags_of("_get_tour_json").model);
        assert!(!flags_of("export_js_file").model);
        let users_methods = ResUsers.methods();
        let flags_of = |name: &str| {
            users_methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        assert!(flags_of("_compute_tour_enabled").depends == vec!["create_date".to_string()]);
        assert!(flags_of("switch_tour_enabled").model);
        // the ir.http extension registers session_info without @api.model
        let methods = IrHttp.methods();
        assert_eq!(methods.len(), 1);
        assert_eq!(methods[0].name, "session_info");
        assert!(!methods[0].flags.model);
    }

    // -- ir.http extension ---------------------------------------------------

    #[tokio::test]
    async fn test_session_info_adds_the_tour_state() {
        let env = test_env();
        let user = env.user();
        seed(&env, &user, "tour_enabled", v!(false)).await;
        let recs = env.model("ir.http");
        let ret = call(&recs, "session_info", &[]).await.unwrap();
        let Ret::Value(info) = ret else { panic!("expected a value") };
        assert_eq!(info.get("tour_enabled"), Some(&v!(false)));
        // tour_enabled is false, so get_current_tour answers None
        assert_eq!(info.get("current_tour"), Some(&null));
        // the base keys are still there
        assert_eq!(info.get("uid"), Some(&v!(1)));
    }

    // -- res.users extension -------------------------------------------------

    #[tokio::test]
    async fn test_switch_tour_enabled_writes_the_current_user() {
        let env = test_env();
        let recs = env.model("res.users");
        let ret = call(&recs, "switch_tour_enabled", &[v!(true)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(true));
        assert_eq!(env.user().get("tour_enabled").await.unwrap(), v!(true));
        let ret = call(&recs, "switch_tour_enabled", &[v!(false)]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(false));
        assert_eq!(env.user().get("tour_enabled").await.unwrap(), v!(false));
    }

    #[tokio::test]
    async fn test_get_current_tour_without_the_tour_enabled_flag() {
        let env = test_env();
        // the flag of the current user, false: Python returns None
        seed(&env, &env.user(), "tour_enabled", v!(false)).await;
        let recs = env.model("web_tour.tour");
        // tour_enabled false: Python returns None
        let ret = call(&recs, "get_current_tour", &[]).await.unwrap();
        assert!(matches!(ret, Ret::None));
    }

    #[tokio::test]
    async fn test_get_current_tour_without_tours_to_run() {
        let env = test_env();
        let user = env.user();
        seed(&env, &user, "tour_enabled", v!(true)).await;
        let recs = env.model("web_tour.tour");
        // the search finds nothing on the null cursor: `bool(..) and ..` -> False
        let ret = call(&recs, "get_current_tour", &[]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(false));
    }

    #[tokio::test]
    async fn test_get_tour_json_by_name_without_a_tour() {
        let env = test_env();
        let recs = env.model("web_tour.tour");
        let ret = call(&recs, "get_tour_json_by_name", &[v!("nope")]).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, v!(false));
    }

    // -- tour.py -------------------------------------------------------------

    #[tokio::test]
    async fn test_get_tour_json_shape() {
        set_tour_rows(vec![vals! {"id": v!(1), "name": "onboarding", "url": "/odoo", "custom": v!(false)}]);
        set_step_rows(vec![
            vals! {"id": v!(9), "trigger": "a", "content": "do a", "run": "click", "tooltip_position": "bottom"},
            vals! {"id": v!(10), "trigger": "b", "content": null, "run": null, "tooltip_position": "top"},
        ]);
        let mut registry = test_registry();
        install_method(&mut registry, "web_tour.tour", Method::new("read", read_tour_rows));
        install_method(&mut registry, "web_tour.tour.step", Method::new("read", read_step_rows));
        let env = env_of(registry);
        let recs = tour_recs(&env, &[1]);
        seed(&env, &recs, "rainbow_man_message", v!("<b>Good job!</b>")).await;

        let ret = call(&recs, "_get_tour_json", &[]).await.unwrap();
        let Ret::Value(json) = ret else { panic!("expected a value") };
        let obj = json.as_object().unwrap();
        assert!(!obj.contains_key("id"));
        assert_eq!(obj.get("name"), Some(&v!("onboarding")));
        assert_eq!(obj.get("url"), Some(&v!("/odoo")));
        assert_eq!(obj.get("custom"), Some(&v!(false)));
        assert_eq!(obj.get("rainbowManMessage"), Some(&v!("<b>Good job!</b>")));
        let steps = obj.get("steps").and_then(Value::as_array).unwrap();
        assert_eq!(steps.len(), 2);
        // the steps went through get_steps_json (renamed key, empty content dropped)
        assert_eq!(steps[0].get("tooltipPosition"), Some(&v!("bottom")));
        assert!(steps[0].get("content").is_some());
        assert!(!steps[1].as_object().unwrap().contains_key("content"));
    }

    #[tokio::test]
    async fn test_get_steps_json_renames_and_drops() {
        set_step_rows(vec![
            vals! {"id": v!(1), "trigger": "a", "content": "text", "run": "click", "tooltip_position": "right"},
            vals! {"id": v!(2), "trigger": "b", "content": null, "run": null, "tooltip_position": "left"},
            vals! {"id": v!(3), "trigger": "c", "content": v!(""), "run": null, "tooltip_position": "top"},
        ]);
        let mut registry = test_registry();
        install_method(&mut registry, "web_tour.tour.step", Method::new("read", read_step_rows));
        let env = env_of(registry);
        let recs = env.model("web_tour.tour.step");
        let ret = call(&recs, "get_steps_json", &[]).await.unwrap();
        let Ret::Value(steps) = ret else { panic!("expected a value") };
        let steps = steps.as_array().unwrap();
        assert_eq!(steps.len(), 3);
        let first = steps[0].as_object().unwrap();
        assert_eq!(first.get("trigger"), Some(&v!("a")));
        assert_eq!(first.get("tooltipPosition"), Some(&v!("right")));
        assert!(!first.contains_key("tooltip_position"));
        assert!(!first.contains_key("id"));
        assert_eq!(first.get("content"), Some(&v!("text")));
        // no content key when falsy
        assert!(!steps[1].as_object().unwrap().contains_key("content"));
        assert!(!steps[2].as_object().unwrap().contains_key("content"));
    }

    #[tokio::test]
    async fn test_export_js_file_builds_the_attachment_action() {
        set_step_rows(vec![vals! {"id": v!(5), "trigger": "a", "content": "go", "run": null, "tooltip_position": "bottom"}]);
        let mut registry = test_registry();
        install_method(&mut registry, "web_tour.tour.step", Method::new("read", read_step_rows));
        let env = env_of(registry);
        let recs = tour_recs(&env, &[1]);
        seed(&env, &recs, "name", v!("onboarding")).await;

        let ret = call(&recs, "export_js_file", &[]).await.unwrap();
        let Ret::Value(action) = ret else { panic!("expected a value") };
        assert_eq!(action.get("type"), Some(&v!("ir.actions.act_url")));
        assert_eq!(action.get("url"), Some(&v!("/web/content/42?download=true")));
    }

    #[tokio::test]
    async fn test_export_js_file_js_content_shape() {
        set_step_rows(vec![vals! {"id": v!(5), "trigger": "a", "content": "go", "run": null, "tooltip_position": "bottom"}]);
        let mut registry = test_registry();
        install_method(&mut registry, "web_tour.tour.step", Method::new("read", read_step_rows));
        let env = env_of(registry);
        let recs = tour_recs(&env, &[1]);
        seed(&env, &recs, "name", v!("my_tour")).await;

        call(&recs, "export_js_file", &[]).await.unwrap();
        let values = ATTACHMENT_VALS.with(|slot| slot.lock().unwrap().clone());
        let raw = values.get("raw").and_then(Value::as_binary).unwrap();
        let js = String::from_utf8(raw.to_vec()).unwrap();
        // `json.dumps(steps, indent=4)` indents from column 0 (it does not
        // know where the template embeds it)
        assert_eq!(
            js,
            "import { registry } from '@web/core/registry';\n\n\
             registry.category(\"web_tour.tours\").add(\"my_tour\", {\n\
             \x20   steps: () => [\n\
             \x20   {\n\
             \x20       \"trigger\": \"a\",\n\
             \x20       \"content\": \"go\",\n\
             \x20       \"run\": null,\n\
             \x20       \"tooltipPosition\": \"bottom\"\n\
             \x20   }\n\
             ]\n\
             })"
        );
        assert_eq!(values.get("name"), Some(&v!("my_tour.js")));
        assert_eq!(values.get("mimetype"), Some(&v!("application/javascript")));
        assert_eq!(values.get("res_model"), Some(&v!("web_tour.tour")));
        assert_eq!(values.get("res_id"), Some(&v!(1)));
    }

    #[tokio::test]
    async fn test_compute_sharing_url_uses_the_base_url() {
        let mut registry = test_registry();
        install_method(&mut registry, "web_tour.tour", Method::new("get_base_url", base_url_stub));
        let env = env_of(registry);
        let recs = tour_recs(&env, &[1]);
        seed(&env, &recs, "name", v!("onboarding")).await;
        call(&recs, "_compute_sharing_url", &[]).await.unwrap();
        assert_eq!(
            recs.get("sharing_url").await.unwrap(),
            v!("http://localhost:8069/odoo?tour=onboarding")
        );
    }

    #[test]
    fn test_json_dumps_indent4() {
        let value = serde_json::json!({"trigger": "a", "tooltipPosition": "bottom"});
        assert_eq!(
            json_dumps_indent4(&value).unwrap(),
            "{\n    \"trigger\": \"a\",\n    \"tooltipPosition\": \"bottom\"\n}"
        );
        let list = serde_json::json!(["a", 2]);
        assert_eq!(json_dumps_indent4(&list).unwrap(), "[\n    \"a\",\n    2\n]");
    }
}
