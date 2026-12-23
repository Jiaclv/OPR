//! Port of `odoo/addons/portal/models/ir_http.py` (unit portal-mdl-ir_http):
//! the `ir.http` extension registering `portal` among the frontend
//! translation modules and enriching the frontend session information with
//! the onboarding tour of the user.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// The current request (`request` of odoo.http), with the unbound case made
/// explicit: the Python proxy raises outside of a request.
fn request_of(hook: &str) -> OdooResult<odoo_http::requestlib::Request> {
    odoo_http::root::request_opt().ok_or_else(|| {
        OdooError::internal(format!("no request bound (set by the application door): {hook:?}"))
    })
}

/// `class IrHttp(models.AbstractModel)`, `_inherit = 'ir.http'`
/// (ir_http.py:7).
pub struct IrHttp;

impl ModelDef for IrHttp {
    fn module(&self) -> &'static str {
        "portal"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.http"]).abstract_()
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @classmethod
            Method::new("_get_translation_frontend_modules_name", _get_translation_frontend_modules_name)
                .model(),
            // @api.model
            Method::new("get_frontend_session_info", get_frontend_session_info).model(),
        ]
    }
}

odoo_orm::method! {
    /// `_get_translation_frontend_modules_name()` (ir_http.py:11): the modules
    /// whose translations are served to the frontend, plus `portal`.
    async fn _get_translation_frontend_modules_name(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // mods = super()._get_translation_frontend_modules_name()
        let mods = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(mods) => mods,
            _ => Err(OdooError::internal(
                "ir.http._get_translation_frontend_modules_name() did not return a value",
            ))?,
        };
        // return mods + ['portal']
        let mut names: Vec<Value> = mods.as_slice().unwrap_or_default().to_vec();
        names.push(Value::from("portal"));
        Ok(Ret::Value(Value::from_vec(names)))
    }
}

odoo_orm::method! {
    /// `get_frontend_session_info(self)` (ir_http.py:16), `@api.model`: the
    /// frontend session information, with the user's onboarding tour.
    async fn get_frontend_session_info(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // result = super().get_frontend_session_info()
        let mut result = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(result) => Object::from_value(&result)?,
            _ => return Err(OdooError::internal(
                "ir.http.get_frontend_session_info() did not return a dict",
            )),
        };
        let request = request_of("get_frontend_session_info")?;
        // if request.session.uid:
        if request.session().uid().is_truthy() {
            // result["tour_enabled"] = self.env.user.tour_enabled
            let tour_enabled = recs.env().user().get("tour_enabled").await?;
            result.insert("tour_enabled".into(), tour_enabled.clone());
            // if self.env.user.tour_enabled:
            //     result["current_tour"] = self.env["web_tour.tour"].get_current_tour()
            if tour_enabled.is_truthy() {
                let current_tour = recs
                    .model("web_tour.tour")
                    .call("get_current_tour", &[], &Object::new())
                    .await?;
                let Ret::Value(current_tour) = current_tour else {
                    return Err(OdooError::internal(
                        "web_tour.tour.get_current_tour() did not return a value",
                    ));
                };
                result.insert("current_tour".into(), current_tour);
            }
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The classes of this file, for the unit's `defs()`.
pub fn defs() -> Vec<std::sync::Arc<dyn ModelDef>> {
    vec![std::sync::Arc::new(IrHttp)]
}
