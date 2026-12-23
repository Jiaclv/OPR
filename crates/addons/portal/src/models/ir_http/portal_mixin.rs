//! Port of `odoo/addons/portal/models/portal_mixin.py` (unit portal-mdl-ir_http):
//! the `portal.mixin` — the portal access URL / security token of the
//! records shared with customers.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `str(uuid.uuid4())` (portal_mixin.py:38): the `uuid` crate is not in this
/// unit's dependency list — a `todo!()` until the portal crate manifest
/// carries it.
fn uuid4_str() -> String {
    todo!("TODO(port): portal_mixin.py:38 needs the uuid crate (workspace uuid) for str(uuid.uuid4())")
}

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The id of a single record as the `Value` a dict entry carries (`None` for
/// an empty recordset, like Python's `record.id`).
fn first_id(recs: &Records) -> Value {
    recs.ids().first().map(odoo_orm::identifiers::Id::to_value).unwrap_or(null)
}

/// `class PortalMixin(models.AbstractModel)`, `_name = 'portal.mixin'`
/// (portal_mixin.py:9).
pub struct PortalMixin;

impl ModelDef for PortalMixin {
    fn module(&self) -> &'static str {
        "portal"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("portal.mixin") // _name
            .description("Portal Mixin") // _description
            .abstract_()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // access_url = fields.Char(
            //     'Portal Access URL', compute='_compute_access_url',
            //     help='Customer Portal URL')
            FieldDef::char("access_url")
                .string("Portal Access URL")
                .compute("_compute_access_url")
                .help("Customer Portal URL"),
            // access_token = fields.Char('Security Token', search='_search_access_token', copy=False)
            FieldDef::char("access_token")
                .string("Security Token")
                .search("_search_access_token")
                .copy(false),
            // to display the warning from specific model
            // access_warning = fields.Text("Access warning", compute="_compute_access_warning")
            FieldDef::text("access_warning").string("Access warning").compute("_compute_access_warning"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_search_access_token", _search_access_token),
            Method::new("_compute_access_warning", _compute_access_warning),
            Method::new("_compute_access_url", _compute_access_url),
            Method::new("_portal_ensure_token", _portal_ensure_token),
            Method::new("_get_share_url", _get_share_url),
            Method::new("_get_access_action", _get_access_action),
            // @api.model
            Method::new("action_share", action_share).model(),
            Method::new("get_portal_url", get_portal_url),
        ]
    }
}

odoo_orm::method! {
    /// `_search_access_token(self, operator, value)` (portal_mixin.py:21):
    /// the search of the token field.
    async fn _search_access_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        // if operator not in ('in', 'not in'):
        //     return NotImplemented
        if operator != "in" && operator != "not in" {
            return Err(OdooError::internal("NotImplemented"));
        }
        // return [('access_token', operator, value)]
        Ok(Ret::Value(v!([v!(["access_token", operator.as_str(), value])])))
    }
}

odoo_orm::method! {
    /// `_compute_access_warning(self)` (portal_mixin.py:26): the default is
    /// no warning.
    #[allow(non_snake_case)]
    async fn _compute_access_warning(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // for mixin in self:
        //     mixin.access_warning = ''
        for mixin in recs.iter() {
            mixin.set("access_warning", "").await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_access_url(self)` (portal_mixin.py:30): the default URL is
    /// the record anchor.
    #[allow(non_snake_case)]
    async fn _compute_access_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // for record in self:
        //     record.access_url = '#'
        for record in recs.iter() {
            record.set("access_url", "#").await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_portal_ensure_token(self)` (portal_mixin.py:34): Get the current
    /// record access token.
    async fn _portal_ensure_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // if not self.access_token:
        if !recs.get("access_token").await?.is_truthy() {
            // we use a `write` to force the cache clearing otherwise
            // `return self.access_token` will return False
            recs.sudo(true)
                .write(vals! {"access_token": uuid4_str()})
                .await?;
        }
        Ok(Ret::Value(recs.get("access_token").await?))
    }
}

odoo_orm::method! {
    /// `_get_share_url(self, redirect=False, signup_partner=False, pid=None,
    /// share_token=True)` (portal_mixin.py:41): Build the url of the record
    /// that will be sent by mail and adds additional parameters such as
    /// access_token to bypass the recipient's rights, signup_partner to
    /// allows the user to create easily an account, hash token to allow the
    /// user to be authenticated in the chatter of the record portal view, if
    /// applicable.
    ///
    /// :param redirect : Send the redirect url instead of the direct portal
    ///   share url
    /// :param signup_partner: allows the user to create an account with
    ///   pre-filled fields.
    /// :param pid: = partner_id - when given, a hash is generated to allow
    ///   the user to be authenticated in the portal chatter, if any in the
    ///   target page, if the user is redirected to the portal instead of the
    ///   backend.
    /// :return: the url of the record with access parameters, if any.
    async fn _get_share_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let redirect: bool = p.get("redirect", false)?;
        let signup_partner: bool = p.get("signup_partner", false)?;
        let pid: Option<Value> = p.opt("pid")?;
        let share_token: bool = p.get("share_token", true)?;
        p.done()?;
        recs.ensure_one()?;
        let mut params = Object::new();
        // if redirect:
        //     # model / res_id used by mail/view to check access on record
        //     params = {'model': self._name, 'res_id': self.id}
        if redirect {
            params.insert("model".into(), Value::from(recs.model_name()));
            params.insert("res_id".into(), first_id(recs));
        }
        // if share_token and hasattr(self, 'access_token'):
        //     self.check_access('read')
        //     params['access_token'] = self._portal_ensure_token()
        if share_token && recs.class().field("access_token").is_some() {
            recs.check_access("read").await?;
            let access_token = ret_value(
                recs.call("_portal_ensure_token", &[], &Object::new()).await?,
                "portal.mixin._portal_ensure_token",
            )?;
            params.insert("access_token".into(), access_token);
        }
        // if pid and (sign_token := self._sign_token(pid)):
        if let Some(pid) = pid.filter(Value::is_truthy) {
            let sign_token =
                ret_value(recs.call("_sign_token", &[pid.clone()], &Object::new()).await?, "mail.thread._sign_token")?;
            if sign_token.is_truthy() {
                params.insert("pid".into(), pid);
                params.insert("hash".into(), sign_token);
            }
        }
        // if signup_partner and hasattr(self, 'partner_id') and self.partner_id:
        //     params.update(self.partner_id.signup_get_auth_param()[self.partner_id.id])
        if signup_partner
            && recs.class().field("partner_id").is_some()
            && recs.get("partner_id").await?.is_truthy()
        {
            let partner = recs.recs("partner_id").await?;
            let partner_id = first_id(&partner);
            let signup_params = ret_value(
                partner.call("signup_get_auth_param", &[], &Object::new()).await?,
                "res.partner.signup_get_auth_param",
            )?;
            let auth_params = signup_params
                .get(&partner_id.to_string())
                .cloned()
                .ok_or_else(|| OdooError::internal(format!("KeyError: {partner_id}")))?;
            if let Some(auth_params) = auth_params.as_object() {
                for (key, value) in auth_params {
                    params.insert(key.clone(), value.clone());
                }
            }
        }
        // return '%s?%s' % ('/mail/view' if redirect else self.access_url,
        //                   url_encode(params))
        let base = if redirect { "/mail/view".to_string() } else { recs.get("access_url").await?.to_string() };
        Ok(Ret::Value(Value::from(format!("{base}?{}", odoo_http::requestlib::url_encode(&params)))))
    }
}

odoo_orm::method! {
    /// `_get_access_action(self, access_uid=None, force_website=False)`
    /// (portal_mixin.py:74): Instead of the classic form view, redirect to
    /// the online document for portal users or if force_website=True.
    async fn _get_access_action(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let access_uid: Option<i64> = p.opt("access_uid")?;
        let force_website: bool = p.get("force_website", false)?;
        p.done()?;
        recs.ensure_one()?;

        let mut user = recs.env().user();
        let mut record = recs.clone();
        // if access_uid:
        if let Some(access_uid) = access_uid {
            // try:
            //     record.check_access('read')
            // except exceptions.AccessError:
            //     return super()._get_access_action(...)
            if let Err(OdooError::AccessError(_)) = record.check_access("read").await {
                return Ok(cx.call_super(
                    recs,
                    args,
                    &vals! {"access_uid": access_uid, "force_website": force_website},
                )
                .await?);
            }
            // user = self.env['res.users'].sudo().browse(access_uid)
            user = recs.model("res.users").browse(vec![odoo_orm::identifiers::Id::Db(access_uid)]).sudo(true);
            // record = self.with_user(user)
            record = recs.with_user(access_uid);
        }
        // if user.share or force_website:
        if user.get("share").await?.is_truthy() || force_website {
            // try:
            //     record.check_access('read')
            // except exceptions.AccessError:
            //     if force_website:
            //         return {...act_url with record.access_url...}
            //     else:
            //         pass
            // else:
            //     return {...act_url with record._get_share_url()...}
            match record.check_access("read").await {
                Err(OdooError::AccessError(_)) => {
                    if force_website {
                        return Ok(Ret::Value(v!({
                            "type": "ir.actions.act_url",
                            "url": record.get("access_url").await?,
                            "target": "self",
                            "res_id": first_id(&record),
                        })));
                    }
                }
                Err(exc) => return Err(exc),
                Ok(()) => {
                    let share_url = ret_value(
                        record.call("_get_share_url", &[], &Object::new()).await?,
                        "portal.mixin._get_share_url",
                    )?;
                    return Ok(Ret::Value(v!({
                        "type": "ir.actions.act_url",
                        "url": share_url,
                        "target": "self",
                        "res_id": first_id(&record),
                    })));
                }
            }
        }
        // return super()._get_access_action(access_uid=..., force_website=...)
        Ok(cx
            .call_super(recs, args, &vals! {"access_uid": access_uid.map(Value::from).unwrap_or(null), "force_website": force_website})
            .await?)
    }
}

odoo_orm::method! {
    /// `action_share(self)` (portal_mixin.py:114), `@api.model`: the share
    /// wizard action of the active record.
    async fn action_share(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // action = self.env["ir.actions.actions"]._for_xml_id("portal.portal_share_action")
        let action = ret_value(
            recs.model("ir.actions.actions")
                .call("_for_xml_id", &[v!("portal.portal_share_action")], &Object::new())
                .await?,
            "ir.actions.actions._for_xml_id",
        )?;
        let mut action = Object::from_value(&action)?;
        // action['context'] = {'active_id': self.env.context['active_id'],
        //                      'active_model': self.env.context['active_model'],
        //                      **literal_eval(action['context'])}
        let active_id = recs
            .env()
            .context()
            .get("active_id")
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'active_id'"))?;
        let active_model = recs
            .env()
            .context()
            .get("active_model")
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'active_model'"))?;
        let action_context = action.get("context").cloned().unwrap_or(null);
        // literal_eval(action['context']): the context field of an action is a
        // Python literal string
        let literal = odoo_tools::safe_eval::const_eval(action_context.as_str().unwrap_or_default())?;
        let mut context = vals! {"active_id": active_id, "active_model": active_model};
        if let Some(literal) = literal.as_object() {
            for (key, value) in literal {
                context.insert(key.clone(), value.clone());
            }
        }
        action.insert("context".into(), Value::Object(context));
        Ok(Ret::Value(Value::Object(action)))
    }
}

odoo_orm::method! {
    /// `get_portal_url(self, suffix=None, report_type=None, download=None,
    /// query_string=None, anchor=None, share_token=True)`
    /// (portal_mixin.py:121): Get a portal url for this model, including
    /// access_token if enabled. The associated route must handle the flags
    /// for them to have any effect.
    ///
    /// - suffix: string to append to the url, before the query string
    /// - report_type: report_type query string, often one of: html, pdf, text
    /// - download: set the download query string to true
    /// - query_string: additional query string
    /// - anchor: string to append after the anchor #
    /// - share_token: boolean to add the access token of the record in portal
    ///   url
    async fn get_portal_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let suffix: Option<String> = p.opt("suffix")?;
        let report_type: Option<String> = p.opt("report_type")?;
        let download: Option<Value> = p.opt("download")?;
        let query_string: Option<String> = p.opt("query_string")?;
        let anchor: Option<String> = p.opt("anchor")?;
        let share_token: bool = p.get("share_token", true)?;
        p.done()?;
        recs.ensure_one()?;
        // url = self.access_url + (suffix if suffix else '')
        let mut url = recs.get("access_url").await?.to_string();
        if let Some(suffix) = suffix.filter(|suffix| !suffix.is_empty()) {
            url.push_str(&suffix);
        }
        let mut query_params: Vec<String> = Vec::new();
        // if share_token:
        //     query_params.append('access_token=%s' % self._portal_ensure_token())
        if share_token {
            let token = ret_value(
                recs.call("_portal_ensure_token", &[], &Object::new()).await?,
                "portal.mixin._portal_ensure_token",
            )?;
            query_params.push(format!("access_token={token}"));
        }
        // if report_type:
        //     query_params.append('report_type=%s' % report_type)
        if let Some(report_type) = report_type.filter(|value| !value.is_empty()) {
            query_params.push(format!("report_type={report_type}"));
        }
        // if download:
        //     query_params.append('download=true')
        if download.is_some_and(|value| value.is_truthy()) {
            query_params.push("download=true".to_string());
        }
        // if query_string:
        //     query_params.append(query_string.lstrip('&'))
        if let Some(query_string) = query_string.filter(|value| !value.is_empty()) {
            query_params.push(query_string.trim_start_matches('&').to_string());
        }
        // if query_params:
        //     url += '?' + '&'.join(query_params)
        if !query_params.is_empty() {
            url.push('?');
            url.push_str(&query_params.join("&"));
        }
        // if anchor:
        //     url += '#%s' % anchor
        if let Some(anchor) = anchor.filter(|value| !value.is_empty()) {
            url.push('#');
            url.push_str(&anchor);
        }
        Ok(Ret::Value(Value::from(url)))
    }
}

/// The classes of this file, for the unit's `defs()`.
pub fn defs() -> Vec<std::sync::Arc<dyn ModelDef>> {
    vec![std::sync::Arc::new(PortalMixin)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fields and methods of the mixin, in the Python file order.
    #[test]
    fn mixin_shape() {
        let fields = PortalMixin.fields();
        assert_eq!(
            fields.iter().map(|field| field.name.as_str()).collect::<Vec<_>>(),
            ["access_url", "access_token", "access_warning"],
        );
        let access_token = fields.iter().find(|field| field.name == "access_token").expect("field");
        assert_eq!(access_token.search.as_ref().and_then(|spec| spec.as_name()), Some("_search_access_token"));
        assert_eq!(access_token.copy, Some(false));
        let access_url = fields.iter().find(|field| field.name == "access_url").expect("field");
        assert_eq!(access_url.compute.as_ref().and_then(|spec| spec.as_name()), Some("_compute_access_url"));
        assert_eq!(access_url.help.as_deref(), Some("Customer Portal URL"));

        assert_eq!(
            PortalMixin.methods().iter().map(|method| method.name).collect::<Vec<_>>(),
            [
                "_search_access_token",
                "_compute_access_warning",
                "_compute_access_url",
                "_portal_ensure_token",
                "_get_share_url",
                "_get_access_action",
                "action_share",
                "get_portal_url",
            ],
        );
        assert!(PortalMixin.methods()[6].flags.model, "action_share is @api.model");
    }

    /// `ret_value` reads `Ret::None` as the falsy `False`.
    #[test]
    fn ret_value_none_is_falsy() {
        assert_eq!(ret_value(Ret::None, "x").unwrap(), v!(false));
        assert_eq!(ret_value(Ret::Value(v!("token")), "x").unwrap(), v!("token"));
    }
}
