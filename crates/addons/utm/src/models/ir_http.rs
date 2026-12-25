//! Port of `odoo/addons/utm/models/ir_http.py` (26 lines), `utm_campaign.py`
//! (61), `utm_medium.py` (45), `utm_mixin.py` (259), `utm_source.py` (59),
//! `utm_stage.py` (16) and `utm_tag.py` (27) (unit utm-mdl-ir_http): the
//! `ir.http` UTM cookies hook and the tracking models.
//!
//! The model classes live in the submodules next to this file, one per Python
//! file; `defs()` below lists them in the Python file order. The `ir.http`
//! extension itself is defined here.

// Explicit paths: the porting unit scratch crate loads this file through
// `#[path]`, where the default `mod x;` lookup does not find the siblings.
#[path = "ir_http/utm_mixin.rs"]
pub mod utm_mixin;
#[path = "ir_http/utm_campaign.rs"]
pub mod utm_campaign;
#[path = "ir_http/utm_medium.rs"]
pub mod utm_medium;
#[path = "ir_http/utm_source.rs"]
pub mod utm_source;
#[path = "ir_http/utm_stage.rs"]
pub mod utm_stage;
#[path = "ir_http/utm_tag.rs"]
pub mod utm_tag;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `ir.http` (ir_http.py:7, a `models.AbstractModel`): the `_inherit =
/// 'ir.http'` extension storing the UTM url parameters as cookies.
pub struct IrHttp;

impl ModelDef for IrHttp {
    fn module(&self) -> &'static str {
        "utm"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'ir.http'`, no `_name`: a pure extension.
        ModelMeta::extending(&["ir.http"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_utm_domain_cookies", get_utm_domain_cookies).model(),
            Method::new("_set_utm", _set_utm).model(),
            Method::new("_post_dispatch", _post_dispatch).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@classmethod get_utm_domain_cookies(cls)` (ir_http.py:11): the cookie
    /// domain, the host of the incoming request.
    pub async fn get_utm_domain_cookies(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        // Python: `return request.httprequest.host` -- the request object and
        // its host live in odoo-http, not a dependency of this unit.
        todo!("TODO(port): ir_http.py:12 uses request.httprequest.host (unit http-core)")
    }
}

odoo_orm::method! {
    /// `@classmethod _set_utm(cls, response)` (ir_http.py:15): make sure the
    /// response is an odoo Response, then store every UTM url parameter as a
    /// cookie (for a month, on the request host).
    pub async fn _set_utm(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let response: Value = p.get("response", null)?;
        p.done()?;
        // Python: `response = Response.load(response)` -- the Response object
        // cannot cross `Records::call` (the base `_post_dispatch` carries the
        // same seam, unit http-routing); `domain` and the cookie writes below
        // need it too.
        let domain = match recs.call("get_utm_domain_cookies", &[], &Object::new()).await? {
            Ret::Value(domain) => domain,
            _ => return Err(OdooError::internal("get_utm_domain_cookies did not return a value")),
        };
        // the url parameters of the request (`request.params`) and its cookies
        let params = recs.env().get_http_params()?;
        let cookies = recs.env().cookies();
        let tracking = utm_mixin::tracking_field_triples(recs).await?;
        let to_set = utm_cookies_to_set(&params, &cookies, &tracking);
        let _ = (response, domain);
        if to_set.is_empty() {
            return Ok(Ret::None);
        }
        // response.set_cookie(cookie_name, value, max_age=31*24*3600, domain=domain,
        //                     cookie_type='optional')
        todo!("TODO(port): ir_http.py:21 response.set_cookie -- needs the Response object (unit http-routing)")
    }
}

/// The computation of `_set_utm`: the `(cookie_name, value)` pairs the request
/// asks to store — a url parameter of the tracking fields whose cookie differs
/// from it. The pure part of the hook, testable without a request.
pub fn utm_cookies_to_set(
    params: &Object,
    cookies: &Object,
    tracking: &[(Value, Value, Value)],
) -> Vec<(String, String)> {
    let mut to_set = Vec::new();
    for (url_parameter, _field_name, cookie_name) in tracking {
        let Some(url_parameter) = url_parameter.as_str() else { continue };
        let Some(cookie_name) = cookie_name.as_str() else { continue };
        let Some(value) = params.get(url_parameter) else { continue };
        let differs = cookies.get(cookie_name).map(|cookie| !cookie.py_eq(value)).unwrap_or(true);
        if differs {
            if let Some(value) = value.as_str() {
                to_set.push((cookie_name.to_string(), value.to_string()));
            }
        }
    }
    to_set
}

odoo_orm::method! {
    /// `@classmethod _post_dispatch(cls, response)` (ir_http.py:24): set the
    /// UTM cookies, then run the base post-dispatch.
    pub async fn _post_dispatch(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let response: Value = p.get("response", null)?;
        p.done()?;
        recs.call("_set_utm", &[response], &Object::new()).await?;
        cx.call_super(recs, args, kwargs).await?;
        Ok(Ret::None)
    }
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(IrHttp),
        Arc::new(utm_campaign::UtmCampaign),
        Arc::new(utm_medium::UtmMedium),
        Arc::new(utm_mixin::UtmMixin),
        Arc::new(utm_source::UtmSource),
        Arc::new(utm_stage::UtmStage),
        Arc::new(utm_tag::UtmTag),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_utm_cookies_to_set() {
        // the tracking triples of utm.mixin.tracking_fields()
        let tracking = vec![
            (v!("utm_campaign"), v!("campaign_id"), v!("odoo_utm_campaign")),
            (v!("utm_source"), v!("source_id"), v!("odoo_utm_source")),
            (v!("utm_medium"), v!("medium_id"), v!("odoo_utm_medium")),
        ];
        // a url parameter present and different from its cookie
        let params = vals! {"utm_campaign": "fall_drive", "utm_source": "newsletter"};
        let cookies = vals! {"odoo_utm_campaign": "christmas_special", "odoo_utm_medium": "email"};
        let to_set = utm_cookies_to_set(&params, &cookies, &tracking);
        assert_eq!(
            to_set,
            vec![
                ("odoo_utm_campaign".to_string(), "fall_drive".to_string()),
                ("odoo_utm_source".to_string(), "newsletter".to_string()),
            ]
        );
        // a cookie already equal to the parameter: not set again
        let params = vals! {"utm_medium": "email"};
        let cookies = vals! {"odoo_utm_medium": "email"};
        assert!(utm_cookies_to_set(&params, &cookies, &tracking).is_empty());
        // a url parameter absent from the request: nothing
        let params = Object::new();
        assert!(utm_cookies_to_set(&params, &cookies, &tracking).is_empty());
    }

    #[test]
    fn test_defs_order_and_extension_meta() {
        let defs = defs();
        assert_eq!(defs.len(), 7);
        // ir_http.py first: the pure ir.http extension
        let meta = defs[0].meta();
        assert_eq!(defs[0].module(), "utm");
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.http".to_string()]);
        // then the defining classes, in the Python file order
        assert_eq!(defs[1].meta().name.as_deref(), Some("utm.campaign"));
        assert_eq!(defs[2].meta().name.as_deref(), Some("utm.medium"));
        assert_eq!(defs[3].meta().name.as_deref(), Some("utm.mixin"));
        assert_eq!(defs[4].meta().name.as_deref(), Some("utm.source"));
        assert_eq!(defs[5].meta().name.as_deref(), Some("utm.stage"));
        assert_eq!(defs[6].meta().name.as_deref(), Some("utm.tag"));
    }
}
