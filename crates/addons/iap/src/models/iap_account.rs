//! Port of `odoo/addons/iap/models: iap_account.py (384), iap_enrich_api.py
//! (39), iap_service.py (21), iap_service_pack.py (23), res_config_settings.py
//! (8)` (unit iap-mdl-iap_account).
//!
//! The IAP account model (`iap.account`), the lead-enrichment API model
//! (`iap.enrich.api`), the service / service-pack models and the settings
//! extension.
//!
//! Calls into `iap/tools/iap_tools.py` (`iap_get_endpoint`, `iap_jsonrpc`,
//! the same crate since the integration pass) and the `requests` HTTP calls
//! run through `reqwest`; `module.current_test` reads the
//! `tools::iap_tools` flag (the port's stand-in for
//! `odoo.modules.module.current_test`).

use std::sync::Arc;

use odoo::prelude::*;
use odoo::config::config;
use odoo::netsvc::Logger;
use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::fields::{DefaultFn, SelectionSpec};
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::float_utils::{float_round, RoundingMethod};
use odoo_tools::misc::hash::consteq_str;
use odoo_tools::urls::urljoin;

/// What a model call returned (`Ret` → `Value`), for the dynamic calls whose
/// result is used as a value.
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} returned a recordset, expected a value"))),
    }
}

// `DEFAULT_ENDPOINT = 'https://iap.odoo.com'` (iap_account.py:22) is NOT
// mirrored here: Python never uses this module-local copy (the endpoint
// resolution reads `iap_tools.DEFAULT_ENDPOINT`, iap_tools.py:14/91, and
// nothing imports the iap_account one) — the port keeps only the owner,
// `crate::tools::iap_tools::DEFAULT_ENDPOINT`.

/// `_logger = logging.getLogger(__name__)`
/// (`odoo.addons.iap.models.iap_account`).
fn logger() -> Logger {
    Logger::new("odoo.addons.iap.models.iap_account")
}

/// `iap_tools.iap_get_endpoint(self.env)` — the endpoint of the IAP server
/// (iap_tools.py:90, unit iap-tls-iap_tools; the same crate since the
/// integration).
async fn iap_get_endpoint(recs: &Records) -> OdooResult<String> {
    crate::tools::iap_tools::iap_get_endpoint(recs.env()).await
}

/// `iap_tools.iap_jsonrpc(url=..., params=..., timeout=...)` — the JSON-RPC
/// call to the IAP server (iap_tools.py:104, unit iap-tls-iap_tools; the
/// same crate since the integration). The Python raises
/// `RequestException`/`InsufficientCreditError` on errors; the port returns
/// an `OdooError` for any error (the callers only distinguish
/// success/failure — the exception types are documented in the status file).
/// The Python defaults are `method='call'`, `timeout=15`,
/// `raise_user_error=False`.
async fn iap_jsonrpc(url: &str, params: &Value, timeout: Option<i64>) -> OdooResult<Value> {
    crate::tools::iap_tools::iap_jsonrpc(
        url,
        "call",
        Some(params.clone()),
        timeout.unwrap_or(15).max(0) as u64,
        false,
    )
    .await
    .map_err(OdooError::from)
}

/// `requests.post(url, json=..., timeout=...)` followed by
/// `resp.raise_for_status()` and `resp.json()` — the three lines the Python
/// always runs together (`reqwest`, the port's `requests`).
async fn requests_post_json(url: &str, json: &Value, timeout: i64) -> OdooResult<Value> {
    let client = reqwest::Client::builder().build().map_err(|error| OdooError::internal(error.to_string()))?;
    let response = client
        .post(url)
        .json(&json.to_json())
        .timeout(std::time::Duration::from_secs(timeout.max(0) as u64))
        .send()
        .await
        .map_err(|error| OdooError::internal(error.to_string()))?
        // `resp.raise_for_status()`
        .error_for_status()
        .map_err(|error| OdooError::internal(error.to_string()))?;
    let payload = response
        .json::<serde_json::Value>()
        .await
        .map_err(|error| OdooError::internal(error.to_string()))?;
    Ok(Value::from_json(payload))
}

/// `module.current_test` (`odoo.modules.module`): the flag the test framework
/// flips while tests run. The port keeps it in `tools::iap_tools` (the same
/// crate) until the module machinery grows the real flag — see the status
/// file.
async fn module_current_test() -> OdooResult<bool> {
    Ok(crate::tools::iap_tools::current_test())
}

/// `hashlib.sha1(data).hexdigest()` (iap_account.py:314).
fn sha1_hexdigest(data: &[u8]) -> OdooResult<String> {
    use sha1::Digest;
    let mut hasher = sha1::Sha1::new();
    hasher.update(data);
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

/// `default=lambda s: uuid.uuid4().hex` (iap_account.py:36): the 32
/// hexadecimal characters of a uuid4.
fn default_account_token() -> DefaultFn {
    Arc::new(|_recs: &Records| {
        Box::pin(async {
            Ok(Value::from(uuid::Uuid::new_v4().simple().to_string()))
        })
    })
}

// ---------------------------------------------------------------------------
// IapAccount (iap_account.py:25-384)
// ---------------------------------------------------------------------------

/// `class IapAccount(models.Model)` (iap_account.py:25).
pub struct IapAccount;

impl ModelDef for IapAccount {
    fn module(&self) -> &'static str {
        "iap"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("iap.account").description("IAP Account")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name"),
            FieldDef::many2one("service_id", "iap.service").required(true),
            FieldDef::char("service_name").related("service_id.technical_name"),
            FieldDef::char("service_price_description").related("service_id.price_description"),
            // If True, the service can't be edited anymore
            FieldDef::boolean("service_locked").default(Value::Bool(false)),
            FieldDef::char("description").related("service_id.description"),
            FieldDef::char("account_token")
                .default(default_account_token())
                .help("Account token is your authentication key for this service. Do not share it.")
                .size(43)
                .copy(false)
                .groups("base.group_system"),
            FieldDef::many2many("company_ids", "res.company", "", "", ""),
            // Dynamic fields, which are received from iap server and set when loading the view
            FieldDef::float("balance_amount"),
            FieldDef::char("balance").compute("_compute_balance"),
            FieldDef::boolean("is_balance_below_warning_threshold")
                .compute("_compute_is_balance_below_warning_threshold"),
            FieldDef::float("warning_threshold")
                .string("Email Alert Threshold")
                .default(Value::from(1.0))
                .help("Once you have this many credits or less, the system will automatically notify the following recipients by email. Set to 0 to disable email warnings."),
            FieldDef::many2many("warning_user_ids", "res.users", "", "", "").string("Email Alert Recipients"),
            FieldDef::selection(
                "state",
                SelectionSpec::Static(vec![
                    ("banned".into(), "Banned".into()),
                    ("registered".into(), "Registered".into()),
                    ("unregistered".into(), "Unregistered".into()),
                ]),
            )
            .readonly(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_balance", _compute_balance)
                .depends(&["balance_amount", "service_id.integer_balance", "service_id.unit_name"]),
            Method::new("_compute_is_balance_below_warning_threshold", _compute_is_balance_below_warning_threshold)
                .depends(&["balance_amount", "warning_threshold"]),
            Method::new("validate_warning_alerts", validate_warning_alerts)
                .constrains(&["warning_threshold", "warning_user_ids"]),
            Method::new("web_read", web_read),
            Method::new("action_manage", action_manage),
            Method::new("action_rotate_token", action_rotate_token),
            Method::new("write", write),
            Method::new("_get_account_information_from_iap", _get_account_information_from_iap),
            Method::new("_get_account_info", _get_account_info),
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            // @api.model
            Method::new("get", get).model(),
            // @api.model
            Method::new("get_account_id", get_account_id).model(),
            // @api.model
            Method::new("get_credits_url", get_credits_url).model(),
            // @api.model
            Method::new("_hash_iap_token", _hash_iap_token).model(),
            Method::new("action_buy_credits", action_buy_credits),
            Method::new("action_open_iap_account", action_open_iap_account),
            // @api.model
            Method::new("action_view_my_services", action_view_my_services).model(),
            // @api.model
            Method::new("get_config_account_url", get_config_account_url).model(),
            // @api.model
            Method::new("get_credits", get_credits).model(),
        ]
    }
}

/// `balance_amount = round(account.balance_amount, None if integer_balance
/// else 4)` and `f"{balance_amount} {unit_name or ''}"` (iap_account.py:59-60).
fn balance_display(balance_amount: f64, integer_balance: bool, unit_name: &Value) -> String {
    let balance_amount = if integer_balance {
        balance_amount
    } else {
        float_round(balance_amount, Some(4), None, RoundingMethod::HalfEven)
            .unwrap_or(balance_amount)
    };
    let unit_name = if unit_name.is_truthy() { unit_name.to_string() } else { String::new() };
    // Python `str(float)`: `2.0` keeps its decimal point (`py_float_repr`)
    format!("{} {unit_name}", Value::from(balance_amount))
}

/// The `('service_name', '=', ..., '|', ('company_ids', 'in', ...),
/// ('company_ids', '=', False))` domain of `get` (iap_account.py:232-237).
fn accounts_domain(service_name: &str, company_ids: Vec<Value>) -> Value {
    v!([
        v!(["service_name", "=", service_name]),
        v!("|"),
        v!(["company_ids", "in", Value::from_vec(company_ids)]),
        v!(["company_ids", "=", false]),
    ])
}

/// `f"{account.account_token.split('+')[0]}+disabled"` on a neutralized
/// database (iap_account.py:227).
fn neutralize_token(account_token: &str) -> String {
    // Python: `.split('+')[0]`
    let base = account_token.split('+').next().unwrap_or_default();
    format!("{base}+disabled")
}

/// `information` → the account values of `_get_account_info`
/// (iap_account.py:209-215). The account id argument is unused in Python.
fn account_info_from_information(information: &Value) -> Value {
    let information = information.as_object().cloned().unwrap_or_default();
    v!({
        "balance_amount": information.req("balance").cloned().unwrap_or(null),
        "warning_threshold": information.req("warning_threshold").cloned().unwrap_or(null),
        "state": information.req("registered").cloned().unwrap_or(null),
        // The account exist on IAP, prevent the edition of the service
        "service_locked": true,
    })
}

method! {
    /// `_compute_balance()` (iap_account.py:57).
    async fn _compute_balance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for account in recs.iter() {
            let balance_amount = account.get("balance_amount").await?.to_f64().unwrap_or(0.0);
            let service = account.recs("service_id").await?;
            let integer_balance = service.get("integer_balance").await?.is_truthy();
            let unit_name = service.get("unit_name").await?;
            account.set("balance", balance_display(balance_amount, integer_balance, &unit_name)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_balance_below_warning_threshold()` (iap_account.py:63).
    async fn _compute_is_balance_below_warning_threshold(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for account in recs.iter() {
            let balance_amount = account.get("balance_amount").await?.to_f64().unwrap_or(0.0);
            let warning_threshold = account.get("warning_threshold").await?.to_f64().unwrap_or(0.0);
            account
                .set("is_balance_below_warning_threshold", balance_amount <= warning_threshold)
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `validate_warning_alerts()` (iap_account.py:68) — the
    /// `@api.constrains('warning_threshold', 'warning_user_ids')` check.
    async fn validate_warning_alerts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for account in recs.iter() {
            let warning_threshold = account.get("warning_threshold").await?.to_f64().unwrap_or(0.0);
            if warning_threshold < 0.0 {
                return Err(OdooError::user("Please set a positive email alert threshold."));
            }
            // Python reads `self.warning_user_ids` inside the loop (not
            // `account.`): the recipients of the whole recordset, as written.
            let users_with_no_email = {
                let mut names: Vec<String> = Vec::new();
                for user in recs.recs("warning_user_ids").await?.iter() {
                    if !user.get("email").await?.is_truthy() {
                        names.push(user.get("name").await?.to_string());
                    }
                }
                names
            };
            if !users_with_no_email.is_empty() {
                return Err(OdooError::user(format!(
                    "One of the email alert recipients doesn't have an email address set. Users: {}",
                    users_with_no_email.join(","),
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `web_read(self, *args, **kwargs)` (iap_account.py:79): refresh the IAP
    /// information, then run the base `web_read`.
    async fn web_read(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        recs.call("_get_account_information_from_iap", &[], &Object::new()).await?;
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `action_manage()` (iap_account.py:83).
    async fn action_manage(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let service_name = recs.get("service_name").await?;
        let account_token = recs.get("account_token").await?;
        let url = ret_value(
            recs.call("get_credits_url", &[service_name, account_token], &Object::new()).await?,
            "iap.account.get_credits_url",
        )?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_url",
            "url": url,
            "target": "new",
        })))
    }
}

method! {
    /// `action_rotate_token()` (iap_account.py:91).
    async fn action_rotate_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        if recs.try_lock_for_update(false, None).await?.is_empty() {
            return Err(OdooError::user(
                "Unable to rotate token, another process is busy. Please try later.",
            ));
        }

        let endpoint = iap_get_endpoint(recs).await?;
        // Request the rotation
        let url = urljoin(&endpoint, "/iap/1/request-rotate-account-token")?;
        let data = match requests_post_json(&url, &v!({"old_account_token": recs.get("account_token").await?}), 10).await {
            Ok(data) => data,
            Err(_error) => {
                // Python: `except requests.RequestException: _logger.exception(...)`
                logger().error("IAP rotate token exception");
                return Err(OdooError::user(
                    "Unexpected while contacting IAP. Please contact the support.",
                ));
            }
        };
        if data.get("error").is_some_and(Value::is_truthy) {
            logger().error(format!("IAP rotate token error: {}", data.get("error").cloned().unwrap_or(null)));
            return Err(OdooError::user(
                "Unexpected while contacting IAP. Please contact the support.",
            ));
        }

        // Write new token
        let new_account_token = data.get("new_account_token").cloned().unwrap_or(null);
        if !new_account_token.is_truthy() {
            logger().error("IAP rotate token error: empty new_account_token");
            return Err(OdooError::user(
                "Unexpected while contacting IAP. Please contact the support.",
            ));
        }
        recs.set("account_token", new_account_token).await?;

        if !config().get("test_enable").is_truthy() && !module_current_test().await? {
            recs.env().cr().commit().await?;
        }

        // Confirm the rotation
        let url = urljoin(&endpoint, "/iap/1/confirm-rotate-account-token")?;
        let data = match requests_post_json(&url, &v!({"new_account_token": recs.get("account_token").await?}), 10).await {
            Ok(data) => data,
            Err(_error) => {
                // Python: `except requests.RequestException: _logger.exception(...)`
                logger().error("IAP confirm rotate token exception");
                return Err(OdooError::user(
                    "Unexpected while contacting IAP. Please contact the support.",
                ));
            }
        };
        if data.get("error").is_some_and(Value::is_truthy) {
            logger().error(format!("IAP confirm rotate token error: {}", data.get("error").cloned().unwrap_or(null)));
            return Err(OdooError::user(
                "Unexpected while contacting IAP. Please contact the support.",
            ));
        }

        logger().info(format!("IAP account token rotated. Account ID: {}", recs.id()?.to_value()));
        Ok(Ret::None)
    }
}

method! {
    /// `write(vals)` (iap_account.py:136): push the warning configuration of
    /// the changed accounts to the IAP server.
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;

        let res = cx.call_super(recs, args, kwargs).await?;
        let warning_attribute_in_vals = ["warning_threshold", "warning_user_ids"]
            .iter()
            .any(|attribute| vals.contains_key(*attribute));
        if !recs.env().context().get("disable_iap_update").is_some_and(Value::is_truthy)
            && warning_attribute_in_vals
        {
            let route = "/iap/1/update-warning-email-alerts";
            let endpoint = iap_get_endpoint(recs).await?;
            let url = urljoin(&endpoint, route)?;
            for account in recs.iter() {
                let mut warning_emails: Vec<Value> = Vec::new();
                for user in account.recs("warning_user_ids").await?.iter() {
                    let lang = user.get("lang").await?;
                    let lang = if lang.is_truthy() {
                        lang
                    } else {
                        Value::from(odoo_orm::lang::get_lang(recs, None).await?.code)
                    };
                    warning_emails.push(v!({
                        "email": user.get("email").await?,
                        "lang_code": lang,
                    }));
                }
                let data = v!({
                    "account_token": account.sudo(true).get("account_token").await?,
                    "warning_threshold": account.get("warning_threshold").await?,
                    "warning_emails": Value::from_vec(warning_emails),
                });
                // Python: `iap_jsonrpc(url=url, params=data)` in a
                // `try/except RequestException` that logs a warning.
                if let Err(error) = iap_jsonrpc(&url, &data, None).await {
                    logger().warning(format!("Update of the warning email configuration has failed: {error}"));
                }
            }
        }
        Ok(res)
    }
}

method! {
    /// `_get_account_information_from_iap()` (iap_account.py:160).
    async fn _get_account_information_from_iap(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // During testing, we don't want to call the iap server
        if module_current_test().await? {
            return Ok(Ret::None);
        }
        let route = "/iap/1/get-accounts-information";
        let endpoint = iap_get_endpoint(recs).await?;
        let url = urljoin(&endpoint, route)?;
        let mut iap_accounts: Vec<Value> = Vec::new();
        for account in recs.iter() {
            let service_id = account.recs("service_id").await?;
            if service_id.is_empty() {
                // Python: `for account in self if account.service_id`
                continue;
            }
            iap_accounts.push(v!({
                "token": account.sudo(true).get("account_token").await?,
                "service": service_id.get("technical_name").await?,
            }));
        }
        let dbuuid = ret_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("database.uuid")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?;
        let params = v!({
            "iap_accounts": Value::from_vec(iap_accounts),
            "dbuuid": dbuuid,
        });
        let accounts_information = match iap_jsonrpc(&url, &params, None).await {
            Ok(information) => information,
            Err(error) => {
                logger().warning(format!("Fetch of the IAP accounts information has failed: {error}"));
                recs.env()
                    .user()
                    .call(
                        "_bus_send",
                        &[
                            v!("simple_notification"),
                            v!({
                                "type": "danger",
                                "message": "The IAP server is unreachable and the information may not be up to date. Please try again later.",
                                "sticky": true,
                            }),
                        ],
                        &Object::new(),
                    )
                    .await?;
                return Ok(Ret::None);
            }
        };

        for (token, information) in accounts_information
            .as_object()
            .cloned()
            .unwrap_or_default()
            .into_iter()
        {
            let mut information = information.as_object().cloned().unwrap_or_default();
            information.shift_remove("link_to_service_page");
            let information = Value::Object(information);
            // Python: `self.filtered(lambda acc: secrets.compare_digest(
            //     acc.sudo().account_token, token))` — the tokens are compared
            // by bytes, like `hmac.compare_digest` does.
            let accounts = recs
                .filtered(|acc| {
                    let token = token.clone();
                    Box::pin(async move {
                        let account_token = acc.sudo(true).get("account_token").await?;
                        let Some(account_token) = account_token.as_str() else {
                            return Ok(false);
                        };
                        Ok(consteq_str(account_token, &token))
                    })
                })
                .await?;
            for account in accounts.iter() {
                // Default rounding of 4 decimal places to avoid large decimals
                let account_info = recs
                    .call(
                        "_get_account_info",
                        &[account.id()?.to_value(), information.clone()],
                        &Object::new(),
                    )
                    .await?;

                let account = account.with_context(vals! {"disable_iap_update": true});
                let account_info = match account_info {
                    Ret::Value(Value::Object(object)) => object,
                    _ => return Err(OdooError::internal("_get_account_info did not return a dict")),
                };
                account.write(account_info).await?;

                let service_information = information.get("service").cloned().unwrap_or_else(|| v!({}));
                let service = account.recs("service_id").await?;
                let service_id = service.id()?.to_value();
                recs.model("iap.service.pack")
                    .search(&v!([v!(["service_id", "=", service_id.clone()])]), 0, None, None)
                    .await?
                    .unlink()
                    .await?;
                let mut packs: Vec<Value> = Vec::new();
                for pack in service_information.get("packs").cloned().unwrap_or_else(|| v!([])).as_slice().unwrap_or_default() {
                    packs.push(v!([
                        Command::Create.code(),
                        0,
                        vals! {
                            "name": pack.req("name").cloned().unwrap_or(null),
                            "credit": pack.req("credit").cloned().unwrap_or(null),
                            "price": pack.req("price").cloned().unwrap_or(null),
                            "service_id": service_id.clone(),
                            "iap_service_pack_identifier": pack.req("id").cloned().unwrap_or(null),
                        },
                    ]));
                }
                service
                    .write(vals! {
                        "description": service_information.get("description").cloned().unwrap_or_else(|| v!("")),
                        "price_description": service_information.get("price_description").cloned().unwrap_or_else(|| v!("")),
                        "pack_ids": Value::from_vec(packs),
                    })
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_account_info(account_id, information)` (iap_account.py:209): the
    /// values to write from the IAP information of one account.
    async fn _get_account_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let account_id: Value = p.get("account_id", null)?;
        let information: Value = p.get("information", null)?;
        p.done()?;
        let _ = account_id;
        Ok(Ret::Value(account_info_from_information(&information)))
    }
}

method! {
    /// `create(vals_list)` (iap_account.py:218).
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let _ = &vals_list; // consumed by the super call through `args`

        let accounts = match cx.call_super(recs, args, kwargs).await? {
            Ret::Records(accounts) => accounts,
            _ => return Err(OdooError::internal("iap.account.create did not return a recordset")),
        };
        let db_is_neutralized = ret_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_bool", &[v!("database.is_neutralized")], &Object::new())
                .await?,
            "ir.config_parameter.get_bool",
        )?
        .is_truthy();
        // Internal users may create accounts (e.g. on their first IAP request) but not write on them
        for account in accounts.sudo(true).iter() {
            let name = account.get("name").await?;
            if !name.is_truthy() {
                let service_name = account.recs("service_id").await?.get("name").await?;
                account.set("name", service_name).await?;
            }
            if db_is_neutralized {
                // Disable new accounts on a neutralized database
                let account_token = account.get("account_token").await?;
                let Some(account_token) = account_token.as_str() else {
                    return Err(OdooError::internal(format!(
                        "the account_token of {} is not a string",
                        account
                    )));
                };
                account.set("account_token", neutralize_token(account_token)).await?;
            }
        }
        Ok(Ret::Records(accounts))
    }
}

method! {
    /// `get(service_name, force_create=True)` (iap_account.py:231): find or
    /// create the IAP account of a service, keeping the account visible on
    /// ``self``'s cursor even though it may have been created on another one.
    async fn get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let service_name: String = p.get("service_name", String::new())?;
        let force_create: bool = p.get("force_create", true)?;
        p.done()?;

        let env = recs.env();
        let company_ids: Vec<Value> = env.companies().await?.ids().iter().map(Id::to_value).collect();
        let domain = accounts_domain(&service_name, company_ids);
        let mut accounts = recs.search(&domain, 0, None, Some("id desc")).await?;
        let accounts_without_token = accounts
            .filtered(|acc| {
                Box::pin(async move { Ok(!acc.sudo(true).get("account_token").await?.is_truthy()) })
            })
            .await?;
        if !accounts_without_token.is_empty() {
            // Python: `with self.pool.cursor() as cr:` — in case of a further
            // error that will rollback the database, we should use a different
            // SQL cursor to avoid undo the accounts deletion.
            let registry = Arc::clone(env.registry());
            let cr = registry.cursor(false).await?;
            let updated: Records = cr
                .autoclose(|cr| {
                    let env = env.clone();
                    let recs = recs.clone();
                    let domain = domain.clone();
                    let accounts = accounts.clone();
                    let accounts_without_token = accounts_without_token.clone();
                    async move {
                        // Flush the pending operations to avoid a deadlock.
                        env.flush_all().await?;
                        // Python: `self.with_env(self.env(cr=cr))`
                        let iap_env = Environment::new(
                            cr.clone(),
                            env.uid(),
                            env.context().clone(),
                            env.su(),
                            Arc::clone(env.registry()),
                        )?;
                        let iap_account = recs.with_env(iap_env);
                        // Need to use sudo because regular users do not have delete right
                        let to_delete = iap_account
                            .search(
                                &{
                                    let mut entries = domain.as_slice().unwrap_or_default().to_vec();
                                    entries.push(v!(["account_token", "=", false]));
                                    Value::from_vec(entries)
                                },
                                0,
                                None,
                                None,
                            )
                            .await?;
                        to_delete.sudo(true).unlink().await?;
                        Ok(accounts.difference(&accounts_without_token)?)
                    }
                })
                .await?;
            accounts = updated;
        }
        if accounts.is_empty() {
            let service = recs
                .model("iap.service")
                .search(&v!([v!(["technical_name", "=", service_name])]), 0, Some(1), None)
                .await?;
            if service.is_empty() {
                return Err(OdooError::user("No service exists with the provided technical name"));
            }
            if module_current_test().await? {
                // During testing, we don't want to commit the creation of a new IAP account to the database
                let account = recs
                    .sudo(true)
                    .create(vec![vals! {"service_id": service.id()?.to_value()}])
                    .await?;
                return Ok(Ret::Records(account));
            }

            // Python: `with self.pool.cursor() as cr:` — since the account did
            // not exist yet, we will encounter a NoCreditError, which is going
            // to rollback the database and undo the account creation,
            // preventing the process to continue any further.
            let registry = Arc::clone(env.registry());
            let cr = registry.cursor(false).await?;
            let outcome: (Records, Option<Value>) = cr
                .autoclose(|cr| {
                    let env = env.clone();
                    let recs = recs.clone();
                    let domain = domain.clone();
                    let service = service.clone();
                    async move {
                        // Flush the pending operations to avoid a deadlock.
                        env.flush_all().await?;
                        let iap_env = Environment::new(
                            cr.clone(),
                            env.uid(),
                            env.context().clone(),
                            env.su(),
                            Arc::clone(env.registry()),
                        )?;
                        let iap_account = recs.with_env(iap_env);
                        let account = iap_account.search(&domain, 0, Some(1), Some("id desc")).await?;
                        if account.is_empty() {
                            if !force_create {
                                return Ok((account, None));
                            }
                            let account = iap_account
                                .create(vec![vals! {"service_id": service.id()?.to_value()}])
                                .await?;
                            // fetch 'account_token' into cache with this cursor,
                            // as self's cursor cannot see this account
                            let token = account.sudo(true).get("account_token").await?;
                            return Ok((account, Some(token)));
                        }
                        let token = account.sudo(true).get("account_token").await?;
                        Ok((account, Some(token)))
                    }
                })
                .await?;
            let (account, account_token) = outcome;
            let Some(account_token) = account_token else {
                // Python: `return account` — the empty recordset of the other
                // environment (`not force_create` and nothing found).
                return Ok(Ret::Records(account));
            };
            let account = recs.browse(account.ids());
            let field = recs.class().get_field("account_token")?.clone();
            recs.env().cache().set(&account, &field, account_token, false).await?;
            return Ok(Ret::Records(account));
        }
        let accounts_with_company = accounts
            .filtered(|acc| Box::pin(async move { Ok(acc.get("company_ids").await?.is_truthy()) }))
            .await?;
        if !accounts_with_company.is_empty() {
            return Ok(Ret::Records(accounts_with_company.at(0)?));
        }
        Ok(Ret::Records(accounts.at(0)?))
    }
}

method! {
    /// `get_account_id(service_name)` (iap_account.py:284).
    async fn get_account_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let service_name: String = p.get("service_name", String::new())?;
        p.done()?;
        let account = match recs.call("get", &[v!(service_name)], &Object::new()).await? {
            Ret::Records(account) => account,
            _ => return Err(OdooError::internal("iap.account.get did not return a recordset")),
        };
        Ok(Ret::Value(account.id()?.to_value()))
    }
}

method! {
    /// `get_credits_url(service_name, account_token=None)` (iap_account.py:288).
    /// Called notably by: buy more widget, partner_autocomplete, snailmail, ...
    async fn get_credits_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let service_name: String = p.get("service_name", String::new())?;
        let mut account_token: Value = p.get("account_token", null)?;
        p.done()?;
        if config().get("test_enable").is_truthy() || module_current_test().await? {
            return Ok(Ret::Value(v!("test_url")));
        }
        let endpoint = iap_get_endpoint(recs).await?;
        let url = urljoin(&endpoint, "/iap/1/request-link-my-account")?;
        if !account_token.is_truthy() {
            account_token = match recs.call("get", &[v!(service_name.clone())], &Object::new()).await? {
                Ret::Records(account) => account.sudo(true).get("account_token").await?,
                _ => return Err(OdooError::internal("iap.account.get did not return a recordset")),
            };
        }
        let dbuuid = ret_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("database.uuid")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?;
        let data = match requests_post_json(
            &url,
            &v!({
                "account_token": account_token,
                "service_name": service_name,
                "dbuuid": dbuuid,
            }),
            5,
        )
        .await
        {
            Ok(data) => data,
            Err(_error) => {
                // Python: `except requests.RequestException: _logger.exception(...)`
                logger().error("Unable to get My IAP Account's url");
                return Err(OdooError::user(
                    "Unexpected while contacting IAP. Please contact the support.",
                ));
            }
        };
        Ok(Ret::Value(data.req("url").cloned().unwrap_or(null)))
    }
}

method! {
    /// `_hash_iap_token(key)` (iap_account.py:309).
    async fn _hash_iap_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: Value = p.get("key", null)?;
        p.done()?;
        // disregard possible suffix
        // Python: `key = (key or '').split('+')[0]`
        let key = if key.is_truthy() {
            let Some(key) = key.as_str() else {
                return Err(OdooError::internal(format!("the IAP token {key} is not a string")));
            };
            key.split('+').next().unwrap_or_default().to_string()
        } else {
            String::new()
        };
        if key.is_empty() {
            return Err(OdooError::user("The IAP token provided is invalid or empty."));
        }
        Ok(Ret::Value(Value::from(sha1_hexdigest(key.as_bytes())?)))
    }
}

method! {
    /// `action_buy_credits()` (iap_account.py:316).
    async fn action_buy_credits(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut get_kwargs = Object::new();
        get_kwargs.insert("account_token".to_string(), recs.sudo(true).get("account_token").await?);
        get_kwargs.insert("service_name".to_string(), recs.get("service_name").await?);
        let url = ret_value(
            recs.model("iap.account").call("get_credits_url", &[], &get_kwargs).await?,
            "iap.account.get_credits_url",
        )?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_url",
            "url": url,
        })))
    }
}

method! {
    /// `action_open_iap_account()` (iap_account.py:325).
    async fn action_open_iap_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "res_model": recs.model_name(),
            "view_mode": "form",
            "res_id": recs.id()?.to_value(),
            "target": "self",
        })))
    }
}

method! {
    /// `action_view_my_services()` (iap_account.py:335).
    async fn action_view_my_services(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let endpoint = iap_get_endpoint(recs).await?;
        let url = urljoin(&endpoint, "/iap/1/request-link-my-services")?;
        let account_tokens = recs
            .model("iap.account")
            .search(&v!([]), 0, None, None)
            .await?
            .mapped("account_token")
            .await?;
        let data = match requests_post_json(&url, &v!({"account_tokens": Value::from_vec(account_tokens)}), 5).await {
            Ok(data) => data,
            Err(_error) => {
                // Python: `except requests.RequestException: _logger.exception(...)`
                logger().error("action_view_my_services");
                return Err(OdooError::user(
                    "Unexpected while contacting IAP. Please contact the support.",
                ));
            }
        };
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_url",
            "url": data.req("url").cloned().unwrap_or(null),
        })))
    }
}

method! {
    /// `get_config_account_url()` (iap_account.py:352). Called notably by ajax
    /// partner_autocomplete.
    async fn get_config_account_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let account = match recs
            .model("iap.account")
            .call("get", &[v!("partner_autocomplete")], &Object::new())
            .await?
        {
            Ret::Records(account) => account,
            _ => return Err(OdooError::internal("iap.account.get did not return a recordset")),
        };
        let menu = recs
            .env()
            .ref_("iap.iap_account_menu", true)
            .await?
            .ok_or_else(|| OdooError::internal("iap.iap_account_menu not found"))?;
        let has_group = ret_value(
            recs.env()
                .user()
                .call("has_group", &[v!("base.group_no_one")], &Object::new())
                .await?,
            "res.users.has_group",
        )?
        .is_truthy();
        if !has_group {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let menu_id = menu.id()?.to_value();
        let url = if !account.is_empty() {
            format!(
                "/odoo/action-iap.iap_account_action/{}?menu_id={menu_id}",
                account.id()?.to_value()
            )
        } else {
            format!("/odoo/action-iap.iap_account_action?menu_id={menu_id}")
        };
        Ok(Ret::Value(Value::from(url)))
    }
}

method! {
    /// `get_credits(service_name)` (iap_account.py:365).
    async fn get_credits(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let service_name: String = p.get("service_name", String::new())?;
        p.done()?;
        let account = match recs
            .call("get", &[v!(service_name.clone())], &vals! {"force_create": false})
            .await?
        {
            Ret::Records(account) => account,
            _ => return Err(OdooError::internal("iap.account.get did not return a recordset")),
        };
        let mut credit = v!(0);

        if !account.is_empty() {
            let route = "/iap/1/balance";
            let endpoint = iap_get_endpoint(recs).await?;
            let url = urljoin(&endpoint, route)?;
            let dbuuid = ret_value(
                recs.model("ir.config_parameter")
                    .sudo(true)
                    .call("get_str", &[v!("database.uuid")], &Object::new())
                    .await?,
                "ir.config_parameter.get_str",
            )?;
            let params = v!({
                "dbuuid": dbuuid,
                "account_token": account.sudo(true).get("account_token").await?,
                "service_name": service_name,
            });
            // Python: `iap_jsonrpc(url=url, params=params)` in a
            // `try/except RequestException` that logs and returns -1.
            credit = match iap_jsonrpc(&url, &params, None).await {
                Ok(value) => value,
                Err(error) => {
                    logger().info(format!("Get credit error : {error}"));
                    v!(-1)
                }
            };
        }

        Ok(Ret::Value(credit))
    }
}

// ---------------------------------------------------------------------------
// IapEnrichApi (iap_enrich_api.py:8-39)
// ---------------------------------------------------------------------------

/// `class IapEnrichApi(models.AbstractModel)` (iap_enrich_api.py:8).
pub struct IapEnrichApi;

impl IapEnrichApi {
    /// `_DEFAULT_ENDPOINT = 'https://iap-services.odoo.com'` (the class
    /// attribute of the Python class).
    pub const DEFAULT_ENDPOINT: &'static str = "https://iap-services.odoo.com";
}

impl ModelDef for IapEnrichApi {
    fn module(&self) -> &'static str {
        "iap"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("iap.enrich.api").description("IAP Lead Enrichment API").abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_contact_iap", _contact_iap).model(),
            // @api.model
            Method::new("_request_enrich", _request_enrich).model(),
        ]
    }
}

method! {
    /// `_contact_iap(local_endpoint, params)` (iap_enrich_api.py:14).
    async fn _contact_iap(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let local_endpoint: String = p.get("local_endpoint", String::new())?;
        let params: Object = p.get("params", Object::new())?;
        p.done()?;
        let account = match recs.model("iap.account").call("get", &[v!("reveal")], &Object::new()).await? {
            Ret::Records(account) => account,
            _ => return Err(OdooError::internal("iap.account.get did not return a recordset")),
        };
        let dbuuid = ret_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("database.uuid")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?;
        let mut params = params;
        params.insert("account_token".to_string(), account.sudo(true).get("account_token").await?);
        params.insert("dbuuid".to_string(), dbuuid);
        let base_url = ret_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("enrich.endpoint")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?;
        let base_url = if base_url.is_truthy() {
            base_url.to_string()
        } else {
            IapEnrichApi::DEFAULT_ENDPOINT.to_string()
        };
        let url = format!("{base_url}{local_endpoint}");
        Ok(Ret::Value(iap_jsonrpc(&url, &Value::Object(params), Some(300)).await?))
    }
}

method! {
    /// `_request_enrich(lead_emails)` (iap_enrich_api.py:23): contact endpoint
    /// to get enrichment data.
    ///
    /// :param lead_emails: dict{lead_id: email}
    /// :return: dict{lead_id: company data or False}
    /// :raise: several errors, notably
    ///   * InsufficientCreditError: {
    ///     "credit": 4.0,
    ///     "service_name": "reveal",
    ///     "base_url": "https://iap.odoo.com/iap/1/credit",
    ///     "message": "You don't have enough credits on your account to use this service."
    ///     }
    async fn _request_enrich(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let lead_emails: Object = p.get("lead_emails", Object::new())?;
        p.done()?;
        let params = v!({
            "domains": lead_emails,
        });
        recs.call(
            "_contact_iap",
            &[],
            &vals! {"local_endpoint": "/iap/clearbit/1/lead_enrichment_email", "params": params},
        )
        .await
    }
}

// ---------------------------------------------------------------------------
// IapService (iap_service.py:6-21)
// ---------------------------------------------------------------------------

/// `class IapService(models.Model)` (iap_service.py:6).
pub struct IapService;

impl ModelDef for IapService {
    fn module(&self) -> &'static str {
        "iap"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("iap.service")
            .description("IAP Service")
            // _unique_technical_name = models.Constraint(...) — the constraint
            // name is the class attribute name (TableObject `__set_name__`)
            .sql_constraint(SqlConstraint::new(
                "_unique_technical_name",
                "UNIQUE(technical_name)",
                "Only one service can exist with a specific technical_name",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true).translate(true),
            FieldDef::char("technical_name").readonly(true).required(true),
            FieldDef::char("description").required(true).translate(true),
            FieldDef::char("unit_name").required(true).translate(true),
            FieldDef::boolean("integer_balance").required(true),
            FieldDef::char("price_description").translate(true),
            FieldDef::one2many("pack_ids", "iap.service.pack", "service_id").string("Service Packs"),
        ]
    }
}

// ---------------------------------------------------------------------------
// IAPServicePack (iap_service_pack.py:4-23)
// ---------------------------------------------------------------------------

/// `class IAPServicePack(models.Model)` (iap_service_pack.py:4).
pub struct IAPServicePack;

impl ModelDef for IAPServicePack {
    fn module(&self) -> &'static str {
        "iap"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("iap.service.pack")
            .description("IAP Service Pack")
            .sql_constraint(SqlConstraint::new(
                "_unique_iap_service_pack_identifier",
                "UNIQUE(iap_service_pack_identifier)",
                "Only one service pack can exist with a specific iap_service_pack_identifier",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true).readonly(true),
            FieldDef::char("display_name").compute("_compute_display_name"),
            FieldDef::float("credit").required(true).readonly(true),
            FieldDef::float("price").string("Sales Price (EUR)").required(true).readonly(true),
            FieldDef::many2one("service_id", "iap.service").required(true).readonly(true).index(true),
            FieldDef::integer("iap_service_pack_identifier").required(true).readonly(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_compute_display_name", _compute_display_name)]
    }
}

method! {
    /// `_compute_display_name()` (iap_service_pack.py:20).
    async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pack in recs.iter() {
            let credit = pack.get("credit").await?.to_f64().unwrap_or(0.0);
            let service = pack.recs("service_id").await?;
            let integer_balance = service.get("integer_balance").await?.is_truthy();
            let credit = if integer_balance {
                credit
            } else {
                float_round(credit, Some(4), None, RoundingMethod::HalfEven).unwrap_or(credit)
            };
            let name = pack.get("name").await?.to_string();
            let unit_name = service.get("unit_name").await?.to_string();
            let price = pack.get("price").await?.to_f64().unwrap_or(0.0);
            pack.set(
                "display_name",
                format!("{} - {} {} ({} EUR)", name, Value::from(credit), unit_name, Value::from(price)),
            )
            .await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// ResConfigSettings (res_config_settings.py:4-8)
// ---------------------------------------------------------------------------

/// `class ResConfigSettings(models.TransientModel)` (res_config_settings.py:4)
/// — the `_inherit = 'res.config.settings'` extension of the `iap` addon.
pub struct ResConfigSettings;

impl ModelDef for ResConfigSettings {
    fn module(&self) -> &'static str {
        "iap"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.config.settings"]).transient()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("iap_action_view_my_services", iap_action_view_my_services)]
    }
}

method! {
    /// `iap_action_view_my_services()` (res_config_settings.py:7).
    async fn iap_action_view_my_services(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(recs.model("iap.account").call("action_view_my_services", &[], &Object::new()).await?)
    }
}

/// The classes of this unit file, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(IapAccount),
        Arc::new(IapEnrichApi),
        Arc::new(IapService),
        Arc::new(IAPServicePack),
        Arc::new(ResConfigSettings),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::MethodSpec;

    /// The balance display of `_compute_balance` (iap_account.py:59-60).
    #[test]
    fn balance_display_rounds_and_appends_the_unit() {
        // Python: round(1.23456, 4) == 1.2346; f"{1.2346} {'Credits'}"
        assert_eq!(balance_display(1.23456, false, &v!("Credits")), "1.2346 Credits");
        // integer_balance: no rounding (Python round(x, None) keeps x);
        // str(2.0) == '2.0' and an empty unit keeps the space
        assert_eq!(balance_display(2.0, true, &v!("")), "2.0 ");
        assert_eq!(balance_display(0.5, true, &v!("Tokens")), "0.5 Tokens");
        // str(float) keeps the Python shape (py_float_repr)
        assert_eq!(balance_display(-1.5, false, &v!("credits")), "-1.5 credits");
    }

    /// The `get()` search domain (iap_account.py:232-237).
    #[test]
    fn accounts_domain_shape() {
        let domain = accounts_domain("snailmail", vec![v!(1), v!(2)]);
        assert!(domain.py_eq(&v!([
            v!(["service_name", "=", "snailmail"]),
            v!("|"),
            v!(["company_ids", "in", v!([1, 2])]),
            v!(["company_ids", "=", false]),
        ])));
        // no company: `env.companies.ids` is empty, the list stays empty
        let domain = accounts_domain("partner_autocomplete", Vec::new());
        assert!(domain.py_eq(&v!([
            v!(["service_name", "=", "partner_autocomplete"]),
            v!("|"),
            v!(["company_ids", "in", v!([])]),
            v!(["company_ids", "=", false]),
        ])));
    }

    /// The neutralized token of `create` (iap_account.py:227).
    #[test]
    fn neutralize_token_disregards_the_suffix() {
        assert_eq!(neutralize_token("abc+disabled"), "abc+disabled");
        assert_eq!(neutralize_token("abc"), "abc+disabled");
        assert_eq!(neutralize_token(""), "+disabled");
    }

    /// The account values of `_get_account_info` (iap_account.py:209-215).
    #[test]
    fn account_info_from_information_shape() {
        let info = account_info_from_information(&v!({
            "balance": 10.0,
            "warning_threshold": 5,
            "registered": "registered",
            "service": {},
        }));
        assert!(info.py_eq(&v!({
            "balance_amount": 10.0,
            "warning_threshold": 5,
            "state": "registered",
            "service_locked": true,
        })));
    }

    /// The `_DEFAULT_ENDPOINT` class attribute of `IapEnrichApi`.
    #[test]
    fn enrich_api_default_endpoint() {
        assert_eq!(IapEnrichApi::DEFAULT_ENDPOINT, "https://iap-services.odoo.com");
    }

    /// The classes of the unit, in the order of the Python files (the
    /// `res.config.settings` extension is a pure `_inherit`, without `_name`).
    #[test]
    fn defs_lists_every_class_in_file_order() {
        let names: Vec<Option<String>> = defs().iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("iap.account".into()),
                Some("iap.enrich.api".into()),
                Some("iap.service".into()),
                Some("iap.service.pack".into()),
                None,
            ]
        );
    }

    /// The field set of `iap.account`, in the order of the Python class.
    #[tokio::test]
    async fn iap_account_fields() {
        let mut registry = odoo_orm::registry::Registry::init("iap_fields_test", Vec::new());
        let fields = IapAccount.fields();
        let mut class = odoo_orm::model_class::ModelClass::new("iap.account", IapAccount.meta());
        for field in fields {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("iap.account", &name);
            class.fields.insert(name, field);
        }
        registry.models.insert("iap.account".into(), Arc::new(class));
        let registry = Arc::new(registry);
        let env = Environment::detached(Arc::clone(&registry));
        let accounts = env.model("iap.account");
        let names: Vec<&String> = accounts.class().fields.keys().collect();
        assert_eq!(
            names,
            vec![
                &"name".to_string(),
                &"service_id".to_string(),
                &"service_name".to_string(),
                &"service_price_description".to_string(),
                &"service_locked".to_string(),
                &"description".to_string(),
                &"account_token".to_string(),
                &"company_ids".to_string(),
                &"balance_amount".to_string(),
                &"balance".to_string(),
                &"is_balance_below_warning_threshold".to_string(),
                &"warning_threshold".to_string(),
                &"warning_user_ids".to_string(),
                &"state".to_string(),
            ]
        );
        // the related fields are related, the compute fields are computed
        let class = accounts.class();
        assert_eq!(class.get_field("service_name").unwrap().related.as_deref(), Some("service_id.technical_name"));
        assert_eq!(class.get_field("balance").unwrap().compute.as_ref().and_then(MethodSpec::as_name), Some("_compute_balance"));
        assert_eq!(class.get_field("state").unwrap().readonly, Some(true));
        assert_eq!(class.get_field("account_token").unwrap().groups.is_some(), true);
    }
}
