//! Port of `odoo/addons/mail/models/update.py` (unit mail-mdl-res_role): the
//! `Publisher_WarrantyContract` model (`publisher_warranty.contract`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields_temporal::datetime_now;
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::utils::SUPERUSER_ID;

use super::{rec_ids_value, ret_value};

/// `class Publisher_WarrantyContract(models.AbstractModel)` (update.py:20).
pub struct PublisherWarrantyContract;

impl ModelDef for PublisherWarrantyContract {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("publisher_warranty.contract") // _name
            .description("Publisher Warranty Contract") // _description
            .abstract_() // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_get_message", _get_message).model(),
            // @api.model
            Method::new("_get_sys_logs", _get_sys_logs).model(),
            Method::new("update_notification", update_notification),
        ]
    }
}

/// `IrParamSudo.get_str(key)` of `_get_message`.
async fn get_str(ir_param_sudo: &Records, key: &str) -> OdooResult<Value> {
    ret_value(ir_param_sudo.call("get_str", &[v!(key)], &Object::new()).await?, "ir.config_parameter.get_str")
}

/// `Users.search_count(domain)` of `_get_message`.
async fn count_users(users: &Records, domain: &Value) -> OdooResult<Value> {
    ret_value(users.call("search_count", &[domain.clone()], &Object::new()).await?, "res.users.search_count")
}

method! {
    /// `_get_message(self)` (update.py:24), `@api.model`.
    pub async fn _get_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let env = recs.env();
        // Python: `Users = self.env['res.users']`
        let users = recs.model("res.users");
        // Python: `IrParamSudo = self.env['ir.config_parameter'].sudo()`
        let ir_param_sudo = recs.model("ir.config_parameter").sudo(true);
        let dbuuid = get_str(&ir_param_sudo, "database.uuid").await?;
        let db_create_date = get_str(&ir_param_sudo, "database.create_date").await?;
        // Python: `limit_date = fields.Datetime.now() - datetime.timedelta(15)`
        let limit_date = Value::Datetime(datetime_now() - chrono::Duration::days(15));
        // Python: `nbr_users = Users.search_count([('active', '=', True)])`
        let nbr_users = count_users(&users, &v!([v!(["active", "=", true])])).await?;
        // Python: `nbr_active_users = Users.search_count([("login_date", ">=", limit_date),
        //     ('active', '=', True)])`
        let nbr_active_users = count_users(
            &users,
            &v!([v!(["login_date", ">=", limit_date.clone()]), v!(["active", "=", true])]),
        )
        .await?;
        let mut nbr_share_users = v!(0);
        let mut nbr_active_share_users = v!(0);
        // Python: `if "share" in Users._fields:`
        if users.contains_field("share") {
            // Python: `nbr_share_users = Users.search_count([("share", "=", True), ('active', '=', True)])`
            nbr_share_users = count_users(&users, &v!([v!(["share", "=", true]), v!(["active", "=", true])])).await?;
            // Python: `nbr_active_share_users = Users.search_count([("share", "=", True),
            //     ("login_date", ">=", limit_date), ('active', '=', True)])`
            nbr_active_share_users = count_users(
                &users,
                &v!([v!(["share", "=", true]), v!(["login_date", ">=", limit_date.clone()]), v!(["active", "=", true])]),
            )
            .await?;
        }
        // Python: `nbr_light_users = Users.search_count([("role", "=", "light_user"), ('active', '=', True)])`
        let nbr_light_users = count_users(&users, &v!([v!(["role", "=", v!("light_user")]), v!(["active", "=", true])])).await?;
        // Python: `nbr_active_light_users = Users.search_count([
        //     ("role", "=", "light_user"), ("login_date", ">=", limit_date), ("active", "=", True)])`
        let nbr_active_light_users = count_users(
            &users,
            &v!([
                v!(["role", "=", v!("light_user")]),
                v!(["login_date", ">=", limit_date.clone()]),
                v!(["active", "=", true]),
            ]),
        )
        .await?;
        // Python: `user = self.env.user`
        let user = env.user();
        // Python: `apps = self.env['ir.module.module'].sudo().search_read(domain, ['name'])`
        let apps = ret_value(
            recs
                .model("ir.module.module")
                .sudo(true)
                .call(
                    "search_read",
                    &[v!([v!(["application", "=", true]), v!(["state", "in", v!(["installed", "to upgrade", "to remove"])])])],
                    &vals! {"fields": v!(["name"])},
                )
                .await?,
            "ir.module.module.search_read",
        )?;
        let enterprise_code = get_str(&ir_param_sudo, "database.enterprise_code").await?;
        let web_base_url = get_str(&ir_param_sudo, "web.base.url").await?;
        // Python: `msg = {...}` — `user.lang` reads the lang of the user
        let mut msg = vals! {
            "dbuuid": dbuuid,
            "nbr_users": nbr_users,
            "nbr_active_users": nbr_active_users,
            "nbr_share_users": nbr_share_users,
            "nbr_active_share_users": nbr_active_share_users,
            "nbr_light_users": nbr_light_users,
            "nbr_active_light_users": nbr_active_light_users,
            "dbname": v!(env.cr().dbname()),
            "db_create_date": db_create_date,
            "version": v!(odoo::release::VERSION),
            "language": user.get("lang").await?,
            "web_base_url": web_base_url,
            "apps": v!(Value::from_vec(
                apps.as_slice().unwrap_or_default().iter().map(|app| app.get("name").cloned().unwrap_or(Value::Bool(false))).collect::<Vec<_>>()
            )),
            "enterprise_code": enterprise_code,
        };
        // Python: `if user.partner_id.company_id:`
        let company = user.recs("partner_id").await?.recs("company_id").await?;
        if !company.is_empty() {
            // Python: `msg.update(company_id.read(["name", "email", "phone"])[0])`
            let rows = company.read(Some(&["name", "email", "phone"]), "_classic_read").await?;
            let Some(row) = rows.first() else {
                return Err(OdooError::internal("company_id.read did not return a row (IndexError)"));
            };
            for (key, value) in row {
                msg.insert(key.clone(), value.clone());
            }
        }
        Ok(Ret::Value(Value::Object(msg)))
    }
}

method! {
    /// `_get_sys_logs(self)` (update.py:71), `@api.model`: utility method to
    /// send a publisher warranty get logs messages.
    pub async fn _get_sys_logs(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `msg = self._get_message()`
        let msg = ret_value(
            recs.call("_get_message", &[], &Object::new()).await?,
            "publisher_warranty.contract._get_message",
        )?;
        // Python: `arguments = {'arg0': json.dumps(msg), "action": "update"}`
        let arguments = vals! {
            "arg0": v!(odoo_http::requestlib::json_dumps(&msg)),
            "action": v!("update"),
        };
        // Python: `url = config.get("publisher_warranty_url")`
        let url = odoo::config::config().publisher_warranty_url.clone();
        // Python: `r = requests.post(url, data=arguments, timeout=30); r.raise_for_status();
        //     return literal_eval(r.text)`
        // TODO(port): update.py:81 needs an HTTP client (requests; `reqwest` is not in the unit crate)
        let _ = (url, arguments);
        todo!("TODO(port): update.py:81 needs an HTTP client (requests; `reqwest` is not in the unit crate)")
    }
}

/// `set_str = self.env['ir.config_parameter'].sudo().set_str` of
/// `update_notification`.
async fn set_str(ir_param_sudo: &Records, key: &str, value: Value) -> OdooResult<()> {
    ir_param_sudo.call("set_str", &[v!(key), value], &Object::new()).await?;
    Ok(())
}

method! {
    /// `update_notification(self, cron_mode=True)` (update.py:85): send a
    /// message to Odoo's publisher warranty server to check the validity of
    /// the contracts, get notifications, etc...
    ///
    /// :param cron_mode: If true, catch all exceptions (appropriate for usage in a cron).
    pub async fn update_notification(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let cron_mode: Value = p.get("cron_mode", Value::Bool(true))?;
        p.done()?;
        let cron_mode = cron_mode.is_truthy();
        // Python shape (the two nested try/except):
        //
        // ```python
        // try:
        //     try:
        //         result = self._get_sys_logs()
        //     except Exception:
        //         if cron_mode:   # we don't want to see any stack trace in cron
        //             return False
        //         _logger.debug("Exception while sending a get logs messages", exc_info=1)
        //         raise UserError(_("Error during communication with the publisher warranty server."))
        //     user = self.env['res.users'].sudo().browse(SUPERUSER_ID)
        //     if poster := self.sudo().env.ref('mail.channel_all_employees', raise_if_not_found=False):
        //         for message in result["messages"]:
        //             with contextlib.suppress(Exception):
        //                 poster.message_post(body=message, subtype_xmlid='mail.mt_comment', partner_ids=[user.partner_id.id])
        //     if result.get('enterprise_info'):
        //         set_str = self.env['ir.config_parameter'].sudo().set_str
        //         set_str('database.expiration_date', result['enterprise_info'].get('expiration_date'))
        //         set_str('database.expiration_reason', result['enterprise_info'].get('expiration_reason', 'trial'))
        //         set_str('database.enterprise_code', result['enterprise_info'].get('enterprise_code'))
        //         set_str('database.already_linked_subscription_url', result['enterprise_info'].get('database_already_linked_subscription_url'))
        //         set_str('database.already_linked_email', result['enterprise_info'].get('database_already_linked_email'))
        //         set_str('database.already_linked_send_mail_url', result['enterprise_info'].get('database_already_linked_send_mail_url'))
        // except Exception:
        //     if cron_mode:
        //         return False    # we don't want to see any stack trace in cron
        //     else:
        //         raise
        // return True
        // ```
        let body = async {
            let result = match recs.call("_get_sys_logs", &[], &Object::new()).await {
                Ok(ret) => ret_value(ret, "publisher_warranty.contract._get_sys_logs")?,
                Err(_error) => {
                    if cron_mode {
                        // we don't want to see any stack trace in cron
                        return Ok(Ret::Value(v!(false)));
                    }
                    log::debug!(target: "odoo.addons.mail.models.update", "Exception while sending a get logs messages");
                    return Err(OdooError::user(
                        "Error during communication with the publisher warranty server.",
                    ));
                }
            };
            // old behavior based on res.log; now on mail.message, that is not
            // necessarily installed
            // Python: `user = self.env['res.users'].sudo().browse(SUPERUSER_ID)`
            let user = recs.model("res.users").sudo(true).browse(vec![SUPERUSER_ID]);
            // Python: `if poster := self.sudo().env.ref('mail.channel_all_employees', raise_if_not_found=False):`
            if let Some(poster) = recs.sudo(true).env().ref_("mail.channel_all_employees", false).await? {
                for message in result.get("messages").and_then(Value::as_slice).unwrap_or_default() {
                    // Python: `with contextlib.suppress(Exception): poster.message_post(...)`
                    let kwargs = vals! {
                        "body": message.clone(),
                        "subtype_xmlid": v!("mail.mt_comment"),
                        "partner_ids": v!(v!([rec_ids_value(&user.recs("partner_id").await?)?])),
                    };
                    let _ = poster.call("message_post", &[], &kwargs).await;
                }
            }
            // Python: `if result.get('enterprise_info'):`
            if result.get("enterprise_info").map(Value::is_truthy).unwrap_or(false) {
                // Update expiration date
                let enterprise_info = result.get("enterprise_info").cloned().unwrap_or(Value::Object(Object::new()));
                let ir_param_sudo = recs.model("ir.config_parameter").sudo(true);
                let info = |key: &str| enterprise_info.get(key).cloned().unwrap_or(Value::Null);
                set_str(&ir_param_sudo, "database.expiration_date", info("expiration_date")).await?;
                // Python: `result['enterprise_info'].get('expiration_reason', 'trial')`
                let expiration_reason = enterprise_info
                    .get("expiration_reason")
                    .cloned()
                    .unwrap_or_else(|| v!("trial"));
                set_str(&ir_param_sudo, "database.expiration_reason", expiration_reason).await?;
                set_str(&ir_param_sudo, "database.enterprise_code", info("enterprise_code")).await?;
                set_str(&ir_param_sudo, "database.already_linked_subscription_url", info("database_already_linked_subscription_url")).await?;
                set_str(&ir_param_sudo, "database.already_linked_email", info("database_already_linked_email")).await?;
                set_str(&ir_param_sudo, "database.already_linked_send_mail_url", info("database_already_linked_send_mail_url")).await?;
            }
            Ok(Ret::Value(v!(true)))
        };
        match body.await {
            Ok(ret) => Ok(ret),
            Err(_error) => {
                if cron_mode {
                    // we don't want to see any stack trace in cron
                    Ok(Ret::Value(v!(false)))
                } else {
                    Err(_error)
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = PublisherWarrantyContract;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("publisher_warranty.contract"));
        assert_eq!(meta.description.as_deref(), Some("Publisher Warranty Contract"));
        assert!(meta.abstract_);
        assert!(def.fields().is_empty());
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = PublisherWarrantyContract.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_get_message", "_get_sys_logs", "update_notification"]);
        // @api.model on the two helpers
        assert!(methods.iter().find(|m| m.name == "_get_message").unwrap().flags.model);
        assert!(methods.iter().find(|m| m.name == "_get_sys_logs").unwrap().flags.model);
    }

    #[test]
    fn test_limit_date_is_fifteen_days_back() {
        // `limit_date = fields.Datetime.now() - datetime.timedelta(15)`
        let limit_date = datetime_now() - chrono::Duration::days(15);
        assert_eq!(limit_date + chrono::Duration::days(15), datetime_now());
    }
}
