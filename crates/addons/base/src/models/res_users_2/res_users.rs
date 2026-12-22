//! Port of `odoo/addons/base/models/res_users.py` lines 1460-2000 (unit
//! base-res-users-2): the `UsersMultiCompany` extension of `res.users`, the
//! `res.users.identitycheck` wizard, the change-password wizards, the API key
//! models and the module-level `_check_apikey_credentials` helper.

use std::sync::Arc;

use base64::Engine;
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, MethodSpec, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_tools::sql::{CursorSqlExt, SQL, SqlArg};

// the `@check_identity` decorator (res_users.py:97), ported by the sibling
// unit file of the same Python source (models/res_users/check_identity.rs)
use crate::models::res_users::check_identity::check_identity;

/// `_logger = logging.getLogger(__name__)` -- the port emits through
/// `odoo::logging::Logger` (the logger name is the Python one).
fn _logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base.models.res_users")
}

/// The `Ret` of an internal call as a plain `Value` (`None` becomes `null`).
async fn call_value(recs: &Records, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Value> {
    match recs.call(method, args, kwargs).await? {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal(format!(
            "{}.{} returned a recordset where a value was expected",
            recs.model_name(),
            method,
        ))),
    }
}

/// The `Ret` of an internal call as a recordset.
fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None | Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// `time.time()`: seconds since the epoch, as a float.
pub fn time_time() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// `request.httprequest.environ['REMOTE_ADDR'] if request else 'n/a'` -- the
/// client address the API key logs mention.
fn request_ip() -> String {
    match odoo_http::root::request_opt() {
        Some(request) => request.remote_addr().unwrap_or_default(),
        None => "n/a".to_string(),
    }
}

/// `request.httprequest.url_root` (res_users.py:1969): the `scheme://host/`
/// root of the current request. werkzeug builds it from the WSGI environ;
/// odoo-http does not expose an equivalent yet (unit http-core), so this
/// keeps its signature and is a `todo!()`.
pub fn request_url_root() -> Option<String> {
    todo!("TODO(port): res_users.py:1969 uses request.httprequest.url_root (unit http-core)")
}

// ---------------------------------------------------------------------------
// API keys support (res_users.py:1620-1632)
// ---------------------------------------------------------------------------

/// `API_KEY_SIZE = api_key.TOKEN_LENGTH`: the size of an API key, in bytes.
pub const API_KEY_SIZE: usize = odoo_tools::api_key::TOKEN_LENGTH;

/// `API_KEY_SUFFIX = api_key.SUFFIX`.
pub const API_KEY_SUFFIX: &str = odoo_tools::api_key::SUFFIX;

/// `INDEX_SIZE = 8`: the size of the key index stored in database, in hex
/// digits (so 4 bytes, or 20% of the key).
pub const INDEX_SIZE: usize = 8;

// assert api_key.TOKEN_LENGTH * 8 - INDEX_SIZE * 4 >= 128: the hidden part of
// the API key must have at least 128 bits of entropy
const _: () = assert!(
    odoo_tools::api_key::TOKEN_LENGTH * 8 - INDEX_SIZE * 4 >= 128,
    "the hidden part of the API key must have at least 128 bits of entropy"
);

/// `KEY_CRYPT_CONTEXT = CryptContext(['pbkdf2_sha512'],
/// pbkdf2_sha512__rounds=6000)`: the rounds of the KDF the keys are stored
/// with (the default 29000 rounds are unnecessary here: the keys are
/// completely random data, dictionary attacks are not a concern).
pub const KEY_CRYPT_ROUNDS: u32 = 6000;

/// `DEFAULT_PROGRAMMATIC_API_KEYS_LIMIT = 10`: programmatic API key creation
/// is refused if the user already has at least this amount of API keys.
pub const DEFAULT_PROGRAMMATIC_API_KEYS_LIMIT: i64 = 10;

/// The prefix of the passlib `pbkdf2_sha512` hashes (the `CryptContext`
/// machinery itself lives in unit base-res-users, which implements the
/// primitives by hand; this file uses the `pbkdf2` crate, already in the
/// crate's dependency list for the same purpose).
const PBKDF2_PREFIX: &str = "$pbkdf2-sha512$";

/// passlib's `ab64_encode`: base64 without padding, `+` replaced by `.`.
fn ab64_encode(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD
        .encode(data)
        .trim_end_matches('=')
        .replace('+', ".")
}

/// passlib's `ab64_decode`.
fn ab64_decode(encoded: &str) -> OdooResult<Vec<u8>> {
    let s = encoded.replace('.', "+");
    let padded = match s.len() % 4 {
        0 => s,
        2 => format!("{s}=="),
        3 => format!("{s}="),
        _ => return Err(OdooError::internal("invalid ab64 length")),
    };
    base64::engine::general_purpose::STANDARD
        .decode(&padded)
        .map_err(|e| OdooError::internal(format!("invalid ab64: {e}")))
}

/// `pbkdf2_sha512(password, salt, rounds)`: the digest of passlib's KDF.
fn pbkdf2_sha512(password: &[u8], salt: &[u8], rounds: u32) -> Vec<u8> {
    let mut out = vec![0u8; 64]; // sha512 digest size
    pbkdf2::pbkdf2_hmac::<sha2::Sha512>(password, salt, rounds, &mut out);
    out
}

/// `KEY_CRYPT_CONTEXT.hash(k)`: store a key (res_users.py:1733).
pub fn key_crypt_hash(secret: &str) -> OdooResult<String> {
    let mut salt = [0u8; 16];
    rand::fill(&mut salt);
    let digest = pbkdf2_sha512(secret.as_bytes(), &salt, KEY_CRYPT_ROUNDS);
    Ok(format!(
        "{PBKDF2_PREFIX}{KEY_CRYPT_ROUNDS}${}${}",
        ab64_encode(&salt),
        ab64_encode(&digest)
    ))
}

/// `KEY_CRYPT_CONTEXT.verify(key, current_key)`: check a key against its
/// stored hash (res_users.py:1831, res_users.py:1873). passlib raises on an
/// unknown hash format; the port raises the equivalent internal error.
pub fn key_crypt_verify(secret: &str, hashed: &str) -> OdooResult<bool> {
    let Some(rest) = hashed.strip_prefix(PBKDF2_PREFIX) else {
        return Err(OdooError::internal(format!(
            "hash could not be identified: {hashed:?} (passlib ValueError)"
        )));
    };
    let parts: Vec<&str> = rest.split('$').collect();
    if parts.len() != 3 {
        return Err(OdooError::internal(format!("malformed hash: {hashed:?}")));
    }
    let rounds: u32 = parts[0]
        .parse()
        .map_err(|_| OdooError::internal(format!("malformed rounds in hash: {hashed:?}")))?;
    let salt = ab64_decode(parts[1])?;
    let digest = ab64_decode(parts[2])?;
    let computed = pbkdf2_sha512(secret.as_bytes(), &salt, rounds);
    Ok(const_eq(&computed, &digest))
}

/// Constant-time equality of two digests.
fn const_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

/// A relational-field command triple `(code, id, 0)` -- the shape of
/// `Command.unlink(id)` / `Command.link(id)` / `Command.create(values)` over
/// the calling convention (contract §6: the triples are plain tuples).
fn command_triple(command: odoo::Command, id: i64) -> Value {
    Value::from_vec(vec![Value::from(command.code()), Value::from(id), Value::Int(0)])
}

/// `self.env['ir.model.data']._xmlid_to_res_id('base.group_multi_company',
/// raise_if_not_found=False)` -- the id of the multi-company group, if it
/// exists.
async fn group_multi_company_id(recs: &Records) -> OdooResult<Option<i64>> {
    let value = call_value(
        &recs.model("ir.model.data"),
        "_xmlid_to_res_id",
        &[v!("base.group_multi_company")],
        &vals! {"raise_if_not_found": false},
    )
    .await?;
    Ok(value.to_i64())
}

/// Whether the id set of ``a`` equals the id set of ``b`` -- the ids-based
/// recordset comparison of Python (`self.mapped('user_id') == self.env.user`
/// at res_users.py:1681); the port's `==` is identity-based (contract §6).
fn ids_equal_as_sets(a: &Records, b: &Records) -> bool {
    let mut ids: std::collections::HashSet<Id> = a.ids().iter().cloned().collect();
    if ids.len() != b.ids().len() {
        return false;
    }
    b.ids().iter().all(|id| ids.remove(id))
}

// ---------------------------------------------------------------------------
// UsersMultiCompany (res_users.py:1460-1508)
// ---------------------------------------------------------------------------

/// `class UsersMultiCompany(models.Model)` (res_users.py:1460): keep
/// `base.group_multi_company` in sync with the number of companies of a user.
pub struct UsersMultiCompany;

impl ModelDef for UsersMultiCompany {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.users"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("new", new).model(),
        ]
    }
}

/// The body shared by `create` / `write` / `new` (res_users.py:1469-1474,
/// 1484-1489, 1502-1507): link or unlink `base.group_multi_company` so a user
/// has it if and only if they have more than one company.
async fn sync_multi_company_groups(users: &Records, group_multi_company_id: i64) -> OdooResult<()> {
    for user in users.iter() {
        let company_count = user.sudo(true).recs("company_ids").await?.len();
        let group_ids = user.recs("group_ids").await?;
        let has_group = group_ids
            .ids()
            .iter()
            .any(|id| id.as_i64() == Some(group_multi_company_id));
        if company_count <= 1 && has_group {
            user.write(vals! {"group_ids": Value::from_vec(vec![command_triple(
                odoo::Command::Unlink,
                group_multi_company_id,
            )])})
            .await?;
        } else if company_count > 1 && !has_group {
            user.write(vals! {"group_ids": Value::from_vec(vec![command_triple(
                odoo::Command::Link,
                group_multi_company_id,
            )])})
            .await?;
        }
    }
    Ok(())
}

method! {
    /// `create(vals_list)` (res_users.py:1464), `@api.model_create_multi`.
    #[allow(unreachable_code)]
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let users = ret_records(cx.call_super(recs, args, kwargs).await?, "res.users.create")?;
        let group_multi_company_id = group_multi_company_id(recs).await?;
        if let Some(group_multi_company_id) = group_multi_company_id {
            sync_multi_company_groups(&users, group_multi_company_id).await?;
        }
        Ok(Ret::Records(users))
    }
}

method! {
    /// `write(vals)` (res_users.py:1477).
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let res = cx.call_super(recs, args, kwargs).await?;
        if !vals.contains_key("company_ids") {
            return Ok(res);
        }
        let group_multi_company_id = group_multi_company_id(recs).await?;
        if let Some(group_multi_company_id) = group_multi_company_id {
            sync_multi_company_groups(recs, group_multi_company_id).await?;
        }
        Ok(res)
    }
}

method! {
    /// `new(values=None, origin=None, ref=None)` (res_users.py:1493).
    #[allow(unreachable_code)]
    async fn new(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let user = ret_records(cx.call_super(recs, args, kwargs).await?, "res.users.new")?;

        // Python: `if origin: return user` -- an origin recordset cannot travel
        // through the calling convention (contract §13), so the port never
        // takes this branch (see the unit status file, Deviations).
        let group_multi_company_id = group_multi_company_id(recs).await?;
        if let Some(group_multi_company_id) = group_multi_company_id {
            let company_count = user.sudo(true).recs("company_ids").await?.len();
            let group_ids = user.recs("group_ids").await?;
            let has_group = group_ids
                .ids()
                .iter()
                .any(|id| id.as_i64() == Some(group_multi_company_id));
            if company_count <= 1 && has_group {
                user.update(vals! {"group_ids": Value::from_vec(vec![command_triple(
                    odoo::Command::Unlink,
                    group_multi_company_id,
                )])})
                .await?;
            } else if company_count > 1 && !has_group {
                user.update(vals! {"group_ids": Value::from_vec(vec![command_triple(
                    odoo::Command::Link,
                    group_multi_company_id,
                )])})
                .await?;
            }
        }
        Ok(Ret::Records(user))
    }
}

// ---------------------------------------------------------------------------
// res.users.identitycheck (res_users.py:1511-1550)
// ---------------------------------------------------------------------------

/// `class ResUsersIdentitycheck(models.TransientModel)` (res_users.py:1511):
/// wizard used to re-check the user's credentials (password) and eventually
/// revoke access to his account to every device he has an active session on.
///
/// Might be useful before the more security-sensitive operations, users might
/// be leaving their computer unlocked & unattended. Re-checking credentials
/// mitigates some of the risk of a third party using such an unattended
/// device to manipulate the account.
pub struct ResUsersIdentitycheck;

impl ModelDef for ResUsersIdentitycheck {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.users.identitycheck") // _name
            .description("Password Check Wizard") // _description
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("request")
                .readonly(true)
                .groups(odoo_orm::models_fields_access::NO_ACCESS),
            FieldDef::selection(
                "auth_method",
                SelectionSpec::Static(vec![("password".to_string(), "Password".to_string())]),
            )
            .default(MethodSpec::Name("_get_default_auth_method")),
            FieldDef::char("password").store(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_default_auth_method", _get_default_auth_method),
            Method::new("_check_identity", _check_identity),
            Method::new("run_check", run_check),
        ]
    }
}

method! {
    /// `_get_default_auth_method(self)` (res_users.py:1527).
    async fn _get_default_auth_method(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!("password")))
    }
}

method! {
    /// `_check_identity(self)` (res_users.py:1530): check the password from
    /// the context against the user the wizard was created by.
    async fn _check_identity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut credential = vals! {"type": "password"};
        credential.insert("login".to_string(), recs.env().user().get("login").await?);
        credential.insert(
            "password".to_string(),
            recs.env().context().get("password").cloned().unwrap_or(null),
        );
        // self.create_uid._check_credentials(credential, {'interactive': True})
        let result = recs
            .recs("create_uid")
            .await?
            .call("_check_credentials", &[Value::Object(credential)], &vals! {"interactive": true})
            .await;
        match result {
            Ok(_) => Ok(Ret::None),
            // except AccessDenied
            Err(OdooError::AccessDenied(_)) => Err(OdooError::user(
                "Incorrect Password, try again or click on Forgot Password to reset your password.",
            )),
            Err(err) => Err(err),
        }
    }
}

method! {
    /// `run_check(self)` (res_users.py:1541): the password must be in the
    /// context with the key name `'password'`; re-run the action method the
    /// wizard stored on creation.
    #[allow(unreachable_code)]
    async fn run_check(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;

        // assert request, "This method can only be accessed over HTTP"
        let Some(request) = odoo_http::root::request_opt() else {
            return Err(OdooError::internal("assertion failed: This method can only be accessed over HTTP"));
        };
        recs.call("_check_identity", &[], &Object::new()).await?;

        // request.session['identity-check-last'] = time.time() -- the request's
        // session is behind an interior lock; mutate a clone and store it back
        let mut session = request.session();
        session.set("identity-check-last", Value::from(time_time()));
        request.set_session(session);

        // ctx, model, ids, method, args, kwargs = json.loads(self.sudo().request)
        let payload = recs
            .sudo(true)
            .get("request")
            .await?
            .as_str()
            .map(str::to_string)
            .unwrap_or_default();
        let payload: serde_json::Value = serde_json::from_str(&payload)
            .map_err(|e| OdooError::internal(format!("invalid identitycheck payload: {e}")))?;
        let payload = odoo::Value::from_json(payload);
        let items = payload.as_slice().ok_or_else(|| {
            OdooError::internal("the identitycheck payload is not a list")
        })?;
        let item = |index: usize| items.get(index).cloned().unwrap_or(null);
        let ctx = item(0).as_object().cloned().unwrap_or_default();
        let model = item(1).to_string();
        let ids: Vec<Id> = item(2)
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(|value| value.to_i64().map(odoo_orm::identifiers::Id::Db))
            .collect();
        let method = item(3).to_string();
        let method_args = item(4).as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        let method_kwargs = item(5).as_object().cloned().unwrap_or_default();

        // method = getattr(self.env(context=ctx)[model].browse(ids), method);
        // assert getattr(method, '__has_check_identity', False) -- the port has
        // no function attributes (the check_identity wrapper of unit
        // base-res-users is a plain call), so the assert is dropped (see the
        // unit status file, Deviations)
        let env = recs.env().derived(None, Some(ctx), None)?;
        let target = env.model(&model).browse(ids);
        target.call(&method, &method_args, &method_kwargs).await
    }
}

// ---------------------------------------------------------------------------
// change password wizard (res_users.py:1552-1617)
// ---------------------------------------------------------------------------

/// `class ChangePasswordWizard(models.TransientModel)` (res_users.py:1557): a
/// wizard to manage the change of users' passwords. The Python class
/// attribute `_transient_max_hours = 0.2` has no carrier in [`ModelMeta`]
/// (see the unit status file).
pub struct ChangePasswordWizard;

impl ModelDef for ChangePasswordWizard {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("change.password.wizard") // _name
            .description("Change Password Wizard") // _description
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::one2many("user_ids", "change.password.user", "wizard_id")
            .string("Users")
            .default(MethodSpec::Name("_default_user_ids"))]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_default_user_ids", _default_user_ids).model(),
            Method::new("change_password_button", change_password_button),
        ]
    }
}

method! {
    /// `_default_user_ids(self)` (res_users.py:1563): the users listed by the
    /// wizard, from the context of the calling action.
    async fn _default_user_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let context = recs.env().context();
        // active_model == 'res.users' and active_ids or []
        let user_ids = match context.get("active_model").and_then(Value::as_str) {
            Some("res.users") => context.get("active_ids").and_then(Value::to_ids).unwrap_or_default(),
            _ => Vec::new(),
        };
        let users = recs.model("res.users").browse(user_ids);
        let mut commands = Vec::with_capacity(users.len());
        for user in users.iter() {
            // Command.create({'user_id': user.id, 'user_login': user.login})
            commands.push(v!([0, 0, v!({
                "user_id": user.id()?.to_value(),
                "user_login": user.get("login").await?,
            })]));
        }
        Ok(Ret::Value(Value::from_vec(commands)))
    }
}

method! {
    /// `change_password_button(self)` (res_users.py:1572).
    async fn change_password_button(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(call_value(
            &recs.recs("user_ids").await?,
            "change_password_button",
            &[],
            &Object::new(),
        )
        .await?
        .into())
    }
}

/// `class ChangePasswordUser(models.TransientModel)` (res_users.py:1577): a
/// model to configure users in the change password wizard.
pub struct ChangePasswordUser;

impl ModelDef for ChangePasswordUser {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("change.password.user") // _name
            .description("User, Change Password Wizard") // _description
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("wizard_id", "change.password.wizard")
                .string("Wizard")
                .required(true)
                .ondelete("cascade"),
            FieldDef::many2one("user_id", "res.users")
                .string("User")
                .required(true)
                .ondelete("cascade"),
            FieldDef::char("user_login").string("User Login").readonly(true),
            FieldDef::char("new_passwd").string("New Password").default(v!("")),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("change_password_button", user_change_password_button)]
    }
}

method! {
    /// `change_password_button(self)` (res_users.py:1587), decorated with
    /// `@check_identity`: change the passwords of the wizard lines.
    #[allow(unreachable_code, unused_variables, unused_assignments)]
    async fn user_change_password_button(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // @check_identity (res_users.py:1586) -- the decorator's body runs only
        // when the identity was checked within the last 10 minutes.
        if let Some(action) = check_identity(recs, "change_password_button", args, kwargs).await? {
            return Ok(Ret::Value(action));
        }
        for line in recs.iter() {
            let new_passwd = line.get("new_passwd").await?;
            if new_passwd.is_truthy() {
                line.recs("user_id")
                    .await?
                    .call("_change_password", &[new_passwd], &Object::new())
                    .await?;
            }
        }
        // don't keep temporary passwords in the database longer than necessary
        recs.write(vals! {"new_passwd": Value::Bool(false)}).await?;
        if recs.recs("user_id").await?.contains(&recs.env().user())? {
            return Ok(Ret::Value(v!({"type": "ir.actions.client", "tag": "reload"})));
        }
        Ok(Ret::Value(v!({"type": "ir.actions.act_window_close"})))
    }
}

/// `class ChangePasswordOwn(models.TransientModel)` (res_users.py:1598). The
/// Python class attribute `_transient_max_hours = 0.1` has no carrier in
/// [`ModelMeta`] (see the unit status file).
pub struct ChangePasswordOwn;

impl ModelDef for ChangePasswordOwn {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("change.password.own") // _name
            .description("User, change own password wizard") // _description
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("new_password").string("New Password"),
            FieldDef::char("confirm_password").string("New Password (Confirmation)"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_check_password_confirmation", _check_password_confirmation)
                .constrains(&["new_password", "confirm_password"]),
            Method::new("change_password", own_change_password),
        ]
    }
}

method! {
    /// `@api.constrains('new_password', 'confirm_password')
    /// def _check_password_confirmation(self)` (res_users.py:1607).
    async fn _check_password_confirmation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let confirm_password = record.get("confirm_password").await?;
            let new_password = record.get("new_password").await?;
            if !confirm_password.py_eq(&new_password) {
                return Err(OdooError::validation(
                    "The new password and its confirmation must be identical.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `change_password(self)` (res_users.py:1612), decorated with
    /// `@check_identity`: change the password of the current user.
    #[allow(unreachable_code, unused_variables, unused_assignments)]
    async fn own_change_password(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // @check_identity (res_users.py:1611) -- see the note on
        // `user_change_password_button`.
        if let Some(action) = check_identity(recs, "change_password_button", args, kwargs).await? {
            return Ok(Ret::Value(action));
        }
        let new_password = recs.get("new_password").await?;
        recs.env().user().call("_change_password", &[new_password], &Object::new()).await?;
        recs.unlink().await?;
        // reload to avoid a session expired error
        // would be great to update the session id in-place, but it seems dicey
        Ok(Ret::Value(v!({"type": "ir.actions.client", "tag": "reload"})))
    }
}

// ---------------------------------------------------------------------------
// res.users.apikeys (res_users.py:1635-1844)
// ---------------------------------------------------------------------------

/// `check_apikey_credentials(cr, *, scope, key, table='res_users_apikeys')`
/// (res_users.py:1847): check an API key; return the user id if the key is
/// valid, `None` otherwise.
///
/// Python asserts `scope and key`; the port raises the equivalent internal
/// error.
pub async fn check_apikey_credentials(
    cr: &odoo::sql_db::Cursor,
    scope: &str,
    key: &str,
    table: &str,
) -> OdooResult<Option<i64>> {
    if scope.is_empty() || key.is_empty() {
        return Err(OdooError::internal("assertion failed: scope and key required"));
    }
    let index: String = key.chars().take(INDEX_SIZE).collect();
    let sql = SQL::format(
        r#"
        SELECT user_id, key
        FROM %s INNER JOIN res_users u ON (u.id = user_id)
        WHERE
            u.active and index = %s
            AND scope = %s
            AND (
                expiration_date IS NULL OR
                expiration_date >= now() at time zone 'utc'
            )
    "#,
        [
            SqlArg::Sql(SQL::identifier(table)?),
            SqlArg::Value(Value::from(index)),
            SqlArg::Value(Value::from(scope)),
        ],
    )?;
    cr.execute_sql(&sql).await?;
    for row in cr.fetchall_sql(&sql).await? {
        let current_key = row.get(1).and_then(Value::as_str).unwrap_or_default();
        // Python: `if key and KEY_CRYPT_CONTEXT.verify(key, current_key)`
        if !key.is_empty() && key_crypt_verify(key, current_key)? {
            return Ok(row.first().and_then(Value::to_i64));
        }
    }
    Ok(None)
}

/// `class ResUsersApikeys(models.Model)` (res_users.py:1635). `_auto = False`
/// (the table is created by `init`, so the port can have a secret column) and
/// `_allow_sudo_commands = False`.
pub struct ResUsersApikeys;

impl ModelDef for ResUsersApikeys {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.users.apikeys") // _name
            .description("User API Key") // _description
            .auto(false) // so we can have a secret column
            .allow_sudo_commands(false)
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Description").required(true).readonly(true),
            FieldDef::many2one("user_id", "res.users")
                .index(true)
                .required(true)
                .readonly(true)
                .ondelete("cascade"),
            FieldDef::char("scope").string("Scope").required(true).readonly(true),
            FieldDef::datetime("create_date").string("Creation Date").readonly(true),
            FieldDef::datetime("expiration_date").string("Expiration Date").readonly(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("init", init),
            Method::new("remove", remove),
            Method::new("_remove", _remove),
            Method::new("_check_credentials", apikeys_check_credentials),
            Method::new("_check_expiration_date", _check_expiration_date),
            Method::new("_generate", _generate),
            Method::new("_ensure_can_manage_keys_programmatically", _ensure_can_manage_keys_programmatically),
            Method::new("generate", generate).model(),
            Method::new("revoke", revoke).model(),
            Method::new("_gc_user_apikeys", _gc_user_apikeys).autovacuum(true),
        ]
    }
}

method! {
    /// `init(self)` (res_users.py:1647): create the table of the model and
    /// its index (the model has `_auto = False`).
    async fn init(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let table = recs.class().table();
        let cr = recs.env().cr();
        cr.execute_sql(&SQL::format(
            r#"
        CREATE TABLE IF NOT EXISTS %s (
            id serial primary key,
            name varchar not null,
            user_id integer not null REFERENCES res_users(id) ON DELETE CASCADE,
            scope varchar,
            expiration_date timestamp without time zone,
            index varchar(%s) not null CHECK (char_length(index) = %s),
            key varchar not null,
            create_date timestamp without time zone DEFAULT (now() at time zone 'utc')
        )
        "#,
            [
                SqlArg::Sql(SQL::identifier(&table)?),
                SqlArg::Value(Value::from(INDEX_SIZE as i64)),
                SqlArg::Value(Value::from(INDEX_SIZE as i64)),
            ],
        )?)
        .await?;

        let mut index_name = format!("{table}_user_id_index_idx");
        if index_name.len() > 63 {
            // unique determinist index name
            use sha2::Digest;
            let digest = sha2::Sha256::digest(table.as_bytes());
            let hexdigest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            index_name = format!("{}_idx_{}", &table[..50], &hexdigest[..8]);
        }
        cr.execute_sql(&SQL::format(
            "CREATE INDEX IF NOT EXISTS %s ON %s (user_id, index)",
            [SqlArg::Sql(SQL::identifier(&index_name)?), SqlArg::Sql(SQL::identifier(&table)?)],
        )?)
        .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `remove(self)` (res_users.py:1673), decorated with `@check_identity`.
    #[allow(unreachable_code, unused_variables, unused_assignments)]
    async fn remove(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // @check_identity (res_users.py:1672) -- see the note on
        // `user_change_password_button`.
        if let Some(action) = check_identity(recs, "remove", args, kwargs).await? {
            return Ok(Ret::Value(action));
        }
        recs.call("_remove", &[], &Object::new()).await
    }
}

method! {
    /// `_remove(self)` (res_users.py:1676): use the remove() method to remove
    /// an API Key. This method implement logic, but won't check the identity
    /// (mainly used to remove trusted devices).
    async fn _remove(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::Value(v!({"type": "ir.actions.act_window_close"})));
        }
        // Python: `self.env.is_system() or self.mapped('user_id') == self.env.user`
        // -- the recordset comparison is on the ids (see `ids_equal_as_sets`)
        let user_ids = recs.mapped_recs("user_id").await?;
        let is_system = recs.env().is_system().await?;
        let is_owner = ids_equal_as_sets(&user_ids, &recs.env().user());
        if is_system || is_owner {
            let ip = request_ip();
            let scopes = recs.mapped("scope").await?;
            _logger().info(format!(
                "API key(s) removed: scope: <{}> for '{}' (#{}) from {}",
                Value::from_vec(scopes).py_repr(),
                recs.env().user().get("login").await?.to_string(),
                recs.env().uid(),
                ip,
            ));
            recs.sudo(true).unlink().await?;
            recs.env().transaction().invalidate_ormcache("default");
            return Ok(Ret::Value(v!({"type": "ir.actions.act_window_close"})));
        }
        Err(OdooError::access(
            "You can not remove API keys unless they're yours or you are a system user",
        ))
    }
}

method! {
    /// `_check_credentials(self, *, scope, key)` (res_users.py:1690).
    async fn apikeys_check_credentials(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let scope: String = p.get("scope", String::new())?;
        let key: String = p.get("key", String::new())?;
        p.done()?;
        let user_id = check_apikey_credentials(recs.env().cr(), &scope, &key, &recs.class().table()).await?;
        Ok(Ret::Value(match user_id {
            Some(user_id) => Value::from(user_id),
            None => null,
        }))
    }
}

method! {
    /// `_check_expiration_date(self, date)` (res_users.py:1693): to be in a
    /// sudoed environment or to be an administrator to create a persistent
    /// key (no expiration date) or to exceed the maximum duration determined
    /// by the user's privileges.
    async fn _check_expiration_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date: Value = p.get("date", null)?;
        p.done()?;
        if recs.env().is_system().await? {
            return Ok(Ret::None);
        }
        if !date.is_truthy() {
            return Err(OdooError::validation("The API key must have an expiration date"));
        }
        let max_duration = api_key_max_duration(recs).await?;
        let now = chrono::Local::now().naive_local();
        let date = date
            .as_datetime()
            .ok_or_else(|| OdooError::validation("The API key expiration date must be a datetime"))?;
        if date > now + chrono::Duration::seconds((max_duration * 86_400.0) as i64) {
            return Err(OdooError::validation(format!(
                "You cannot exceed {} days.",
                odoo::value::py_float_repr(max_duration),
            )));
        }
        if date <= now {
            return Err(OdooError::validation(
                "You cannot set an expiration date in the past.",
            ));
        }
        Ok(Ret::None)
    }
}

/// `max(group.api_key_duration for group in self.env.user.all_group_ids) or
/// 1.0` -- the maximum key duration of the current user's groups
/// (res_users.py:1701, res_users.py:1892). Python raises `ValueError` on an
/// empty sequence; so does the port.
async fn api_key_max_duration(recs: &Records) -> OdooResult<f64> {
    let durations = recs.env().user().recs("all_group_ids").await?.mapped("api_key_duration").await?;
    let max = durations
        .iter()
        .filter_map(Value::to_f64)
        .fold(None::<f64>, |max, value| Some(max.map_or(value, |max: f64| max.max(value))));
    match max {
        Some(max) if max != 0.0 => Ok(max),
        // Python: `x or 1.0` -- a falsy maximum (0.0) falls back on 1.0
        Some(_) => Ok(1.0),
        None => Err(OdooError::internal("max() arg is an empty sequence")),
    }
}

method! {
    /// `_generate(self, scope, name, expiration_date, readonly=False)`
    /// (res_users.py:1707): generates an api key.
    ///
    /// - `scope`: the scope of the key.
    /// - `name`: the name of the key, mainly intended to be displayed in the UI.
    /// - `expiration_date`: the expiration date of the key.
    /// - `readonly`: whether the generated token be granted read/write or
    ///   read-only accesses.
    ///
    /// Returns the key. This method must be called in sudo to use a duration
    /// greater than that allowed by the user's privileges. For a persistent
    /// key (infinite duration), no value for expiration date.
    #[allow(unreachable_code)]
    async fn _generate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let scope: String = p.get("scope", String::new())?;
        let name: String = p.get("name", String::new())?;
        let expiration_date: Value = p.get("expiration_date", null)?;
        let readonly: bool = p.get("readonly", false)?;
        p.done()?;

        recs.call("_check_expiration_date", &[expiration_date.clone()], &Object::new()).await?;
        // no need to clear the LRU when *adding* a key, only when removing
        let k = odoo_tools::api_key::new_api_key(readonly);
        recs.env()
            .user()
            .invalidate_recordset(Some(&["api_key_ids"]), true)
            .await?;
        let table = recs.class().table();
        let sql = SQL::format(
            r#"
            INSERT INTO %s (name, user_id, scope, expiration_date, key, index)
            VALUES (%s, %s, %s, %s, %s, %s)
            RETURNING id
            "#,
            [
                SqlArg::Sql(SQL::identifier(&table)?),
                SqlArg::Value(Value::from(name)),
                SqlArg::Value(recs.env().user().id()?.to_value()),
                SqlArg::Value(Value::from(scope.clone())),
                SqlArg::Value(if expiration_date.is_truthy() { expiration_date.clone() } else { null }),
                SqlArg::Value(Value::from(key_crypt_hash(&k)?)),
                SqlArg::Value(Value::from(k.chars().take(INDEX_SIZE).collect::<String>())),
            ],
        )?;
        recs.env().cr().execute_sql(&sql).await?;

        let ip = request_ip();
        _logger().info(format!(
            "{} generated: scope: <{}> for '{}' (#{}) from {}",
            recs.class().description(),
            scope,
            recs.env().user().get("login").await?.to_string(),
            recs.env().uid(),
            ip,
        ));

        Ok(Ret::Value(v!(k)))
    }
}

method! {
    /// `_ensure_can_manage_keys_programmatically(self)` (res_users.py:1742):
    /// administrators are exempt from the ICP check, as they could
    /// temporarily enable the setting via set_bool() -- a time window where
    /// anyone could manage API keys programmatically, and an error-prone
    /// three-call process.
    async fn _ensure_can_manage_keys_programmatically(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let icp = recs.model("ir.config_parameter").sudo(true);
        let raw = call_value(&icp, "get_bool", &[v!("base.enable_programmatic_api_keys")], &Object::new()).await?;
        let programmatic_api_keys_enabled = odoo_tools::misc::str2bool(&raw, Some(false))?;
        if !(recs.env().is_system().await? || programmatic_api_keys_enabled) {
            return Err(OdooError::user("Programmatic API keys are not enabled"));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `generate(key, scope, name, expiration_date, readonly=False)`
    /// (res_users.py:1759): generate a new API key with an existing API key.
    ///
    /// The provided `key` must be an existing API key that belongs to the
    /// current user. Its scope must be compatible with `scope`. The
    /// `expiration_date` must be allowed for the user's group.
    ///
    /// To renew a key, generate the new one, store it, and then call `revoke`
    /// on the previous one.
    ///
    /// - `key`: an active API key belonging to the current user.
    /// - `scope`: the scope of the key.
    /// - `name`: the name of the key, mainly intended to be displayed in the UI.
    /// - `expiration_date`: the expiration date of the key. String values may
    ///   be either ISO 8601 dates (`"2026-12-30"`) or space-separated
    ///   datetimes (`"2026-12-30 14:30:00"`).
    /// - `readonly`: whether the generated token be granted read/write or
    ///   read-only accesses.
    ///
    /// Returns the key.
    async fn generate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let scope: String = p.get("scope", String::new())?;
        let name: String = p.get("name", String::new())?;
        let mut expiration_date: Value = p.get("expiration_date", null)?;
        let readonly: bool = p.get("readonly", false)?;
        p.done()?;

        recs.call("_ensure_can_manage_keys_programmatically", &[], &Object::new()).await?;

        // with self.env['res.users']._assert_can_auth(user=key[:INDEX_SIZE]):
        //     ... (the body below, res_users.py:1782-1807)
        crate::models::res_users::auth::assert_can_auth(
            recs,
            Some(Value::from(key.chars().take(INDEX_SIZE).collect::<String>())),
        )
        .await?;
        let attempt: OdooResult<Ret> = async {
            if !matches!(expiration_date, Value::Datetime(_)) {
                let parsed = odoo_orm::fields_temporal::datetime_from_string(&expiration_date)?;
                expiration_date = parsed.map(Value::from).unwrap_or(Value::Bool(false));
            }

            let now = recs.env().cr().now().await?;
            let domain = v!([
                v!(["user_id", "=", recs.env().uid()]),
                "|",
                v!(["expiration_date", "=", Value::Bool(false)]),
                v!(["expiration_date", ">=", Value::from(now)]),
            ]);
            let nb_keys = recs.search_count(&domain, None).await?;
            let icp = recs.model("ir.config_parameter").sudo(true);
            let raw = call_value(
                &icp,
                "get_int",
                &[v!("base.programmatic_api_keys_limit")],
                &vals! {"default": DEFAULT_PROGRAMMATIC_API_KEYS_LIMIT},
            )
            .await?;
            let nb_keys_limit = match raw.to_i64().or_else(|| raw.as_str().and_then(|s| s.parse().ok())) {
                Some(limit) => limit,
                None => {
                    _logger().warning("Invalid value for 'base.programmatic_api_keys_limit', using default value.");
                    DEFAULT_PROGRAMMATIC_API_KEYS_LIMIT
                }
            };
            if nb_keys >= nb_keys_limit {
                return Err(OdooError::user(format!(
                    "Limit of {nb_keys_limit} API keys is reached for programmatic creation",
                )));
            }

            // A key can only generate credentials for its own scope.
            //
            // This is enforced in _check_credentials by validating scope usage,
            // and the validated scope is then reused when calling _generate.
            let uid = call_value(
                &recs.model("res.users.apikeys"),
                "_check_credentials",
                &[],
                &vals! {"scope": Value::from(scope.as_str()), "key": Value::from(key.as_str())},
            )
            .await?
            .to_i64();
            if uid.is_none() || uid != Some(recs.env().uid()) {
                return Err(OdooError::AccessDenied(
                    "The provided API key is invalid or does not belong to the current user.".to_string(),
                ));
            }
            let new_key = call_value(
                recs,
                "_generate",
                &[v!(scope), v!(name), expiration_date, Value::from(readonly)],
                &Object::new(),
            )
            .await?;
            _logger().info(format!(
                "{} {} generated from {}",
                recs.class().description(),
                new_key
                    .as_str()
                    .map(|k| Value::from(k.chars().take(INDEX_SIZE).collect::<String>()))
                    .unwrap_or_else(|| new_key.clone())
                    .py_repr(),
                Value::from(key.chars().take(INDEX_SIZE).collect::<String>()).py_repr(),
            ));

            Ok(Ret::Value(new_key))
        }
        .await;
        // `except AccessDenied:` counts the failure, any other error passes through
        crate::models::res_users::auth::assert_can_auth_exit(
            recs,
            matches!(attempt, Err(OdooError::AccessDenied(_))),
        );
        attempt
    }
}

method! {
    /// `revoke(key)` (res_users.py:1810): revoke an existing API key. If it
    /// exists, the `key` will be removed from the server.
    async fn revoke(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        p.done()?;

        recs.call("_ensure_can_manage_keys_programmatically", &[], &Object::new()).await?;
        // Python: assert key, "key required"
        if key.is_empty() {
            return Err(OdooError::internal("assertion failed: key required"));
        }
        // with self.env['res.users']._assert_can_auth(user=key[:INDEX_SIZE]):
        //     ... (the body below, res_users.py:1820-1835)
        crate::models::res_users::auth::assert_can_auth(
            recs,
            Some(Value::from(key.chars().take(INDEX_SIZE).collect::<String>())),
        )
        .await?;
        let attempt: OdooResult<Ret> = async {
            let table = recs.class().table();
            let sql = SQL::format(
                r#"
                    SELECT id, key
                    FROM %s
                    WHERE
                        index = %s
                        AND (
                            expiration_date IS NULL OR
                            expiration_date >= now() at time zone 'utc'
                        )
                "#,
                [
                    SqlArg::Sql(SQL::identifier(&table)?),
                    SqlArg::Value(Value::from(key.chars().take(INDEX_SIZE).collect::<String>())),
                ],
            )?;
            recs.env().cr().execute_sql(&sql).await?;
            for row in recs.env().cr().fetchall_sql(&sql).await? {
                let key_id = row.first().and_then(Value::to_i64).unwrap_or(0);
                let current_key = row.get(1).and_then(Value::as_str).unwrap_or_default();
                // Python: `if key and KEY_CRYPT_CONTEXT.verify(key, current_key)`
                if !key.is_empty() && key_crypt_verify(&key, current_key)? {
                    recs.model("res.users.apikeys")
                        .browse(vec![odoo_orm::identifiers::Id::Db(key_id)])
                        .call("_remove", &[], &Object::new())
                        .await?;
                    return Ok(Ret::Value(v!(true)));
                }
            }
            Err(OdooError::AccessDenied(
                "The provided API key is invalid.".to_string(),
            ))
        }
        .await;
        // `except AccessDenied:` counts the failure, any other error passes through
        crate::models::res_users::auth::assert_can_auth_exit(
            recs,
            matches!(attempt, Err(OdooError::AccessDenied(_))),
        );
        attempt
    }
}

method! {
    /// `@api.autovacuum def _gc_user_apikeys(self)` (res_users.py:1837):
    /// delete the expired keys.
    async fn _gc_user_apikeys(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let table = recs.class().table();
        let sql = SQL::format(
            r#"
            DELETE FROM %s
            WHERE
                expiration_date IS NOT NULL AND
                expiration_date < now() at time zone 'utc'
        "#,
            [SqlArg::Sql(SQL::identifier(&table)?)],
        )?;
        let cr = recs.env().cr();
        cr.execute_sql(&sql).await?;
        _logger().info(format!(
            "GC {} delete {} entries",
            Value::from(recs.model_name()).py_repr(),
            cr.rowcount().await,
        ));
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// res.users.apikeys.description (res_users.py:1878-1987)
// ---------------------------------------------------------------------------

/// `class ResUsersApikeysDescription(models.TransientModel)`
/// (res_users.py:1878).
pub struct ResUsersApikeysDescription;

impl ModelDef for ResUsersApikeysDescription {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.users.apikeys.description") // _name
            .description("API Key Description") // _description
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Description").required(true),
            FieldDef::selection(
                "scope",
                SelectionSpec::Static(vec![("rpc".to_string(), "RPC".to_string())]),
            )
            .string("Scope")
            .required(true)
            .default(v!("rpc"))
            .help(
                "\n        A token with scope 'A' can only be used for endpoints requiring a bearer token of scope 'A' and\n        can't be used for endpoints requiring any other scope than 'A'.\n        ",
            ),
            FieldDef::integer("available_scopes_count").compute("_compute_available_scopes_count"),
            FieldDef::selection("duration", SelectionSpec::Method("_selection_duration"))
                .string("Duration")
                .required(true)
                .default(MethodSpec::Name("_default_duration")),
            FieldDef::datetime("expiration_date")
                .string("Expiration Date")
                .compute("_compute_expiration_date")
                .store(true)
                .readonly(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_selection_duration", _selection_duration),
            Method::new("_default_duration", _default_duration),
            Method::new("_compute_expiration_date", compute_expiration_date).depends(&["duration"]),
            Method::new("_compute_available_scopes_count", _compute_available_scopes_count).depends(&["scope"]),
            Method::new("_onchange_expiration_date", _onchange_expiration_date).onchange(&["expiration_date"]),
            Method::new("create", description_create).create_multi(),
            Method::new("make_key", make_key),
            Method::new("check_access_make_key", check_access_make_key),
        ]
    }
}

method! {
    /// `_selection_duration(self)` (res_users.py:1882): the duration value is
    /// a string representing the number of days; the persistent duration
    /// (`'0'`, "Never") is only offered to system users, and the other
    /// options are filtered by the maximum duration of the user's groups.
    async fn _selection_duration(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let durations: [(&str, &str); 3] = [
            ("1", "1 Day"),
            ("30", "1 Month"),
            ("365", "1 Year"),
        ];
        // Magic value to detect an infinite duration
        let persistent_duration = ("0", "Never");
        let mut selection: Vec<Value> = durations
            .iter()
            .map(|&(value, label)| v!([value, label]))
            .collect();
        if recs.env().is_system().await? {
            selection.push(v!([persistent_duration.0, persistent_duration.1]));
        } else {
            let max_duration = api_key_max_duration(recs).await?;
            selection.retain(|duration| {
                let days = duration
                    .as_slice()
                    .and_then(|pair| pair.first())
                    .and_then(Value::to_i64)
                    .unwrap_or(-1);
                // Python: `int(duration[0]) <= max_duration`
                (days as f64) <= max_duration
            });
        }
        Ok(Ret::Value(Value::from_vec(selection)))
    }
}

method! {
    /// `_default_duration(self)` (res_users.py:1897): default to 1 month
    /// ('30') if that duration is available for the user's group, otherwise
    /// fall back to the shortest available duration (the first option).
    async fn _default_duration(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let selection = call_value(recs, "_selection_duration", &[], &Object::new()).await?;
        let pairs = selection.as_slice().ok_or_else(|| {
            OdooError::internal("_selection_duration did not return a list")
        })?;
        // Python: `'30' if '30' in dict(selection) else selection[0][0]`
        let has_30 = pairs
            .iter()
            .any(|pair| pair.as_slice().and_then(|pair| pair.first()).and_then(Value::as_str) == Some("30"));
        if has_30 {
            return Ok(Ret::Value(v!("30")));
        }
        // Python raises IndexError on an empty selection; the port raises the
        // equivalent internal error
        let first = pairs.first().and_then(Value::as_slice).and_then(|pair| pair.first()).cloned();
        match first {
            Some(first) => Ok(Ret::Value(first)),
            None => Err(OdooError::internal("IndexError: list index out of range")),
        }
    }
}

method! {
    /// `@api.depends('duration') def _compute_expiration_date(self)`
    /// (res_users.py:1922).
    async fn compute_expiration_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let duration = record.get("duration").await?;
            let duration = duration
                .as_str()
                .and_then(|duration| duration.parse::<i64>().ok())
                .unwrap_or(-1);
            if duration >= 0 {
                // today + timedelta(days=duration) if int(record.duration) else None
                let expiration_date = if duration != 0 {
                    Value::from(odoo_orm::fields_temporal::date_today() + chrono::Duration::days(duration as i64))
                } else {
                    null
                };
                record.set("expiration_date", expiration_date).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `@api.depends('scope') def _compute_available_scopes_count(self)`
    /// (res_users.py:1933).
    async fn _compute_available_scopes_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // selection_values = self._fields['scope'].get_values(self.env)
        let scope = recs.class().get_field("scope")?;
        let selection_values = odoo_orm::fields_selection::selection_get_values(scope, recs).await?;
        for record in recs.iter() {
            record.set("available_scopes_count", selection_values.len() as i64).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `@api.onchange('expiration_date') def _onchange_expiration_date(self)`
    /// (res_users.py:1939).
    async fn _onchange_expiration_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let expiration_date = recs.get("expiration_date").await?;
        let result = recs
            .model("res.users.apikeys")
            .call("_check_expiration_date", &[expiration_date], &Object::new())
            .await;
        match result {
            Ok(_) => Ok(Ret::None),
            // except UserError (ValidationError is a UserError subclass)
            Err(error) if error.is_user_error() => Ok(Ret::Value(v!({
                "warning": v!({
                    "type": "notification",
                    "title": "The API key duration is not correct.",
                    "message": error.args().first().cloned().unwrap_or(null),
                }),
            }))),
            Err(error) => Err(error),
        }
    }
}

method! {
    /// `create(vals_list)` (res_users.py:1951), `@api.model_create_multi`.
    async fn description_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let res = ret_records(cx.call_super(recs, args, kwargs).await?, "res.users.apikeys.description.create")?;
        recs.model("res.users.apikeys")
            .call("_check_expiration_date", &[res.get("expiration_date").await?], &Object::new())
            .await?;
        Ok(Ret::Records(res))
    }
}

method! {
    /// `make_key(self)` (res_users.py:1957), decorated with `@check_identity`:
    /// only create keys for users who can delete their keys.
    #[allow(unreachable_code, unused_variables, unused_assignments)]
    async fn make_key(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // @check_identity (res_users.py:1956) -- see the note on
        // `user_change_password_button`.
        if let Some(action) = check_identity(recs, "make_key", args, kwargs).await? {
            return Ok(Ret::Value(action));
        }
        recs.call("check_access_make_key", &[], &Object::new()).await?;

        let description = recs.sudo(true);
        let k = call_value(
            &recs.model("res.users.apikeys"),
            "_generate",
            &[
                description.get("scope").await?,
                description.get("name").await?,
                recs.get("expiration_date").await?,
                // bool(self.env.context.get('make_readonly_token'))
                Value::from(
                    recs.env()
                        .context()
                        .get("make_readonly_token")
                        .map(Value::is_truthy)
                        .unwrap_or(false),
                ),
            ],
            &Object::new(),
        )
        .await?;
        let scope = description.get("scope").await?;
        // base_url = ((request and request.httprequest.url_root) or "<Your URL>").rstrip('/')
        let base_url = request_url_root().unwrap_or_else(|| "<Your URL>".to_string());
        let base_url = base_url.trim_end_matches('/').to_string();
        description.unlink().await?;

        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "res_model": "res.users.apikeys.show",
            "name": "Save your API Key",
            "views": v!([v!([false, "form"])]),
            "target": "new",
            "context": v!({
                "default_key": k,
                "default_scope": scope,
                "default_base_url": base_url,
            }),
        })))
    }
}

method! {
    /// `check_access_make_key(self)` (res_users.py:1985).
    async fn check_access_make_key(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // self.env.user._is_internal()
        let is_internal = call_value(&recs.env().user(), "_is_internal", &[], &Object::new()).await?;
        if !is_internal.is_truthy() {
            return Err(OdooError::access("Only internal users can create API keys"));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// res.users.apikeys.show (res_users.py:1990-2000)
// ---------------------------------------------------------------------------

/// `class ResUsersApikeysShow(models.Model)` (res_users.py:1990). `_auto =
/// False` (no table); the Python attribute `_table_sql = SQL('(0)')` has no
/// carrier in [`ModelMeta`] (see the unit status file).
pub struct ResUsersApikeysShow;

impl ModelDef for ResUsersApikeysShow {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.users.apikeys.show") // _name
            .description("Show API Key") // _description
            .auto(false) // no table
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // the field 'id' is necessary for the onchange that returns the
            // value of 'key'
            FieldDef::id(),
            FieldDef::char("key").readonly(true),
            FieldDef::char("scope").readonly(true),
            FieldDef::char("base_url").readonly(true),
        ]
    }
}

/// The classes of this Python file, for `res_users_2::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(UsersMultiCompany),
        Arc::new(ResUsersIdentitycheck),
        Arc::new(ChangePasswordWizard),
        Arc::new(ChangePasswordUser),
        Arc::new(ChangePasswordOwn),
        Arc::new(ResUsersApikeys),
        Arc::new(ResUsersApikeysDescription),
        Arc::new(ResUsersApikeysShow),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::MethodChain;
    use odoo_orm::registry::Registry;

    /// Build a model class from its meta, fields and methods (the methods are
    /// grouped into chains, most-derived first). The fields get their
    /// `setup_attrs`, like the registry composition does.
    fn test_class(name: &str, meta: ModelMeta, fields: Vec<FieldDef>, methods: Vec<Method>) -> ModelClass {
        let mut class = ModelClass::new(name, meta);
        for mut field in fields {
            let field_name = field.name.clone();
            field.setup_attrs(name, &field_name);
            class.fields.insert(field_name, field);
        }
        let mut order: Vec<&'static str> = Vec::new();
        let mut grouped: std::collections::HashMap<&'static str, Vec<Method>> = std::collections::HashMap::new();
        for method in methods {
            let chain = grouped.entry(method.name).or_insert_with(|| {
                order.push(method.name);
                Vec::new()
            });
            chain.push(method);
        }
        for name in order {
            let methods = grouped.remove(name).expect("grouped methods");
            class.methods.insert(name.to_string(), Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    method! {
        /// The `_is_system` of the fake `res.users` of the fixture: not a
        /// system user (the superuser mode of the detached environment covers
        /// the system case).
        async fn fake_is_system(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(Value::Bool(false)))
        }
    }

    /// A registry with the classes of this file and the fake `res.users` /
    /// `res.groups` the api key duration logic reads (`all_group_ids`,
    /// `api_key_duration`).
    fn apikey_registry(db_name: &str) -> Arc<Registry> {
        let mut registry = Registry::init(db_name, Vec::new());
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users").description("fake res.users"));
        let mut id_field = FieldDef::id();
        id_field.setup_attrs("res.users", "id");
        users.fields.insert("id".to_string(), id_field);
        let mut all_groups = FieldDef::many2many("all_group_ids", "res.groups", "", "", "")
            .string("Groups and implied groups");
        all_groups.setup_attrs("res.users", "all_group_ids");
        users.fields.insert("all_group_ids".to_string(), all_groups);
        users.methods.insert(
            "_is_system".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_is_system", fake_is_system)])),
        );
        registry.set_model("res.users", Arc::new(users));

        let mut groups = ModelClass::new("res.groups", ModelMeta::new("res.groups").description("fake res.groups"));
        let mut group_id = FieldDef::id();
        group_id.setup_attrs("res.groups", "id");
        groups.fields.insert("id".to_string(), group_id);
        let mut duration = FieldDef::float("api_key_duration").string("API Key Duration");
        duration.setup_attrs("res.groups", "api_key_duration");
        groups.fields.insert("api_key_duration".to_string(), duration);
        registry.set_model("res.groups", Arc::new(groups));

        for def in defs() {
            let meta = def.meta();
            // `UsersMultiCompany` is a pure extension of `res.users`; the
            // fixture composes classes by hand and skips it
            let Some(name) = meta.name.clone() else { continue };
            let class = test_class(&name, meta, def.fields(), def.methods());
            registry.set_model(&name, Arc::new(class));
        }
        Arc::new(registry)
    }

    /// Put the given `api_key_duration` values on the groups of user 2, and
    /// the group ids on the user (all in cache, no database involved).
    async fn set_user_groups(env: &Environment, durations: &[f64]) {
        let group_ids: Vec<Value> = (0..durations.len() as i64).map(|i| Value::from(7 + i)).collect();
        env.model("res.users")
            .browse(vec![Id::Db(2)])
            .update_cache(vals! {"all_group_ids": Value::from_vec(group_ids)}, false)
            .await
            .expect("cache the user's groups");
        for (index, duration) in durations.iter().enumerate() {
            env.model("res.groups")
                .browse(vec![Id::Db(7 + index as i64)])
                .update_cache(vals! {"api_key_duration": Value::from(*duration)}, false)
                .await
                .expect("cache the group duration");
        }
    }

    async fn call_value_or_panic(recs: &Records, method: &str, args: &[Value]) -> Value {
        match recs.call(method, args, &Object::new()).await.expect("call") {
            Ret::Value(value) => value,
            _ => panic!("{method} did not return a value"),
        }
    }

    // Port of the shape tests of `odoo/tools/api_key.py` (the source of the
    // API_KEY_SIZE / API_KEY_SUFFIX constants, res_users.py:1621-1622): the
    // random part is generated but not checked by value.
    #[test]
    fn test_api_key_shape() {
        assert_eq!(API_KEY_SIZE, 20);
        assert_eq!(API_KEY_SIZE, odoo_tools::api_key::TOKEN_LENGTH);
        assert_eq!(API_KEY_SUFFIX, "_oak");
        assert_eq!(API_KEY_SUFFIX, odoo_tools::api_key::SUFFIX);
        assert_eq!(INDEX_SIZE, 8);

        let key = odoo_tools::api_key::new_api_key(false);
        assert_eq!(key.len(), API_KEY_SIZE * 2 + API_KEY_SUFFIX.len(), "{key}");
        assert!(key.ends_with(API_KEY_SUFFIX), "{key}");
        assert!(odoo_tools::api_key::is_api_key(&key), "{key}");
        assert!(odoo_tools::api_key::is_readwrite_api_key(&key), "{key}");
        // the index of a key is its first INDEX_SIZE characters
        // (res_users.py:1859: `index = key[:INDEX_SIZE]`)
        let index: String = key.chars().take(INDEX_SIZE).collect();
        assert_eq!(index, &key[..INDEX_SIZE]);
        assert_eq!(index.len(), INDEX_SIZE);

        let ro_key = odoo_tools::api_key::new_api_key(true);
        assert!(ro_key.starts_with(odoo_tools::api_key::READONLY_PREFIX), "{ro_key}");
        assert!(odoo_tools::api_key::is_api_key(&ro_key), "{ro_key}");
        assert!(odoo_tools::api_key::is_readonly_api_key(&ro_key), "{ro_key}");
        assert!(!odoo_tools::api_key::is_readwrite_api_key(&ro_key), "{ro_key}");

        // two generated keys differ (random values are not checked further)
        assert_ne!(odoo_tools::api_key::new_api_key(false), odoo_tools::api_key::new_api_key(false));
    }

    // `KEY_CRYPT_CONTEXT` (res_users.py:1626-1631): the keys are stored with
    // passlib's `pbkdf2_sha512` at 6000 rounds.
    #[test]
    fn test_key_crypt_hash_verify() {
        let key = "0123456789abcdef0123456789abcdef_oak";
        let hashed = key_crypt_hash(key).expect("hash");
        assert!(hashed.starts_with("$pbkdf2-sha512$6000$"), "{hashed}");
        assert_eq!(hashed.split('$').count(), 5, "{hashed}");
        assert!(key_crypt_verify(key, &hashed).expect("verify"), "{hashed}");
        assert!(!key_crypt_verify("not the key", &hashed).expect("verify"));
        // passlib raises on an unknown hash format; the port does too
        assert!(key_crypt_verify(key, "not a hash").is_err());
    }

    // `_check_expiration_date` (res_users.py:1693): a system user needs no
    // expiration date and no maximum duration; the other users have both.
    #[tokio::test]
    async fn test_check_expiration_date() {
        // superuser mode: `self.env.is_system()` is true, any date passes
        let env = Environment::detached(apikey_registry("test_expiration_system"));
        let recs = env.model("res.users.apikeys");
        recs.call("_check_expiration_date", &[null], &Object::new()).await.expect("no date in sudo");
        let now = chrono::Local::now().naive_local();
        let past = Value::from(now - chrono::Duration::days(1));
        recs.call("_check_expiration_date", &[past], &Object::new()).await.expect("past date in sudo");

        // a regular user with a 30-day maximum duration
        let env = Environment::detached_as(apikey_registry("test_expiration_user"), 2, false);
        set_user_groups(&env, &[30.0]).await;
        let recs = env.model("res.users.apikeys");
        let now = chrono::Local::now().naive_local();

        // `if not date: raise ValidationError("The API key must have an expiration date")`
        let err = recs.call("_check_expiration_date", &[null], &Object::new()).await.expect_err("no date");
        assert!(err.is_user_error(), "{err}");
        assert!(err.to_string().contains("must have an expiration date"), "{err}");

        // `if date <= datetime.datetime.now(): raise ...`
        let past = Value::from(now - chrono::Duration::days(1));
        let err = recs.call("_check_expiration_date", &[past], &Object::new()).await.expect_err("past");
        assert!(err.to_string().contains("expiration date in the past"), "{err}");

        // `if date > now + timedelta(days=max_duration): raise ...`
        let too_far = Value::from(now + chrono::Duration::days(40));
        let err = recs.call("_check_expiration_date", &[too_far], &Object::new()).await.expect_err("too far");
        assert!(err.to_string().contains("You cannot exceed 30"), "{err}");

        // within the duration of the user's groups
        let ok = Value::from(now + chrono::Duration::days(10));
        recs.call("_check_expiration_date", &[ok], &Object::new()).await.expect("within duration");
    }

    // `_selection_duration` (res_users.py:1882): the persistent option is for
    // system users; the other options are filtered by the groups' maximum
    // duration.
    #[tokio::test]
    async fn test_selection_duration() {
        // system user: every duration plus the persistent one
        let env = Environment::detached(apikey_registry("test_selection_system"));
        let recs = env.model("res.users.apikeys.description");
        let selection = call_value_or_panic(&recs, "_selection_duration", &[]).await;
        assert_eq!(
            selection.as_slice().map(<[Value]>::to_vec),
            Some(vec![v!(["1", "1 Day"]), v!(["30", "1 Month"]), v!(["365", "1 Year"]), v!(["0", "Never"])]),
            "{selection}",
        );

        // regular user with a 365-day maximum: everything but the persistent
        let env = Environment::detached_as(apikey_registry("test_selection_365"), 2, false);
        set_user_groups(&env, &[30.0, 365.0]).await;
        let recs = env.model("res.users.apikeys.description");
        let selection = call_value_or_panic(&recs, "_selection_duration", &[]).await;
        assert_eq!(
            selection.as_slice().map(<[Value]>::to_vec),
            Some(vec![v!(["1", "1 Day"]), v!(["30", "1 Month"]), v!(["365", "1 Year"])]),
            "{selection}",
        );

        // regular user with a 30-day maximum: the 365-day option is filtered
        let env = Environment::detached_as(apikey_registry("test_selection_30"), 2, false);
        set_user_groups(&env, &[30.0]).await;
        let recs = env.model("res.users.apikeys.description");
        let selection = call_value_or_panic(&recs, "_selection_duration", &[]).await;
        assert_eq!(
            selection.as_slice().map(<[Value]>::to_vec),
            Some(vec![v!(["1", "1 Day"]), v!(["30", "1 Month"])]),
            "{selection}",
        );

        // a falsy maximum falls back on 1.0 (`... or 1.0`): only 1 day passes
        let env = Environment::detached_as(apikey_registry("test_selection_zero"), 2, false);
        set_user_groups(&env, &[0.0]).await;
        let recs = env.model("res.users.apikeys.description");
        let selection = call_value_or_panic(&recs, "_selection_duration", &[]).await;
        assert_eq!(
            selection.as_slice().map(<[Value]>::to_vec),
            Some(vec![v!(["1", "1 Day"])]),
            "{selection}",
        );
    }

    // `_default_duration` (res_users.py:1897): '30' when available, else the
    // first (shortest) option.
    #[tokio::test]
    async fn test_default_duration() {
        let env = Environment::detached_as(apikey_registry("test_default_30"), 2, false);
        set_user_groups(&env, &[365.0]).await;
        let recs = env.model("res.users.apikeys.description");
        let default = call_value_or_panic(&recs, "_default_duration", &[]).await;
        assert_eq!(default, v!("30"), "{default}");

        // '30' is not available: the first option of the filtered selection
        let env = Environment::detached_as(apikey_registry("test_default_1"), 2, false);
        set_user_groups(&env, &[1.0]).await;
        let recs = env.model("res.users.apikeys.description");
        let default = call_value_or_panic(&recs, "_default_duration", &[]).await;
        assert_eq!(default, v!("1"), "{default}");
    }

    // `@api.depends('duration') _compute_expiration_date`
    // (res_users.py:1922): today + duration days, except duration 0 (no
    // expiration) and negative durations (untouched).
    #[tokio::test]
    async fn test_compute_expiration_date() {
        let env = Environment::detached(apikey_registry("test_compute_expiration"));
        let description = env.model("res.users.apikeys.description");
        let today = odoo_orm::fields_temporal::date_today();

        let record = description
            .new_record(vals! {"duration": v!("30")}, None, None)
            .await
            .expect("new record");
        record.call("_compute_expiration_date", &[], &Object::new()).await.expect("compute");
        let expiration_date = record.get("expiration_date").await.expect("get");
        assert_eq!(
            expiration_date.as_datetime(),
            Some(today.and_time(chrono::NaiveTime::MIN) + chrono::Duration::days(30)),
            "{expiration_date}",
        );

        // duration 0: the expiration date is cleared
        let record = description
            .new_record(vals! {"duration": v!("0")}, None, None)
            .await
            .expect("new record");
        record.call("_compute_expiration_date", &[], &Object::new()).await.expect("compute");
        assert!(!record.get("expiration_date").await.expect("get").is_truthy());

        // a negative duration is left untouched
        let record = description
            .new_record(vals! {"duration": v!("-1")}, None, None)
            .await
            .expect("new record");
        record.call("_compute_expiration_date", &[], &Object::new()).await.expect("compute");
        assert!(!record.get("expiration_date").await.expect("get").is_truthy());
    }

    // `_check_password_confirmation` (res_users.py:1607): the new password
    // and its confirmation must be identical.
    #[tokio::test]
    async fn test_check_password_confirmation() {
        let env = Environment::detached(apikey_registry("test_password_confirmation"));
        let wizard = env.model("change.password.own");

        let record = wizard
            .new_record(vals! {"new_password": v!("s3cret"), "confirm_password": v!("s3cret")}, None, None)
            .await
            .expect("new record");
        record
            .call("_check_password_confirmation", &[], &Object::new())
            .await
            .expect("identical passwords");

        let record = wizard
            .new_record(vals! {"new_password": v!("s3cret"), "confirm_password": v!("s3crer")}, None, None)
            .await
            .expect("new record");
        let err = record
            .call("_check_password_confirmation", &[], &Object::new())
            .await
            .expect_err("different passwords");
        assert!(err.is_user_error(), "{err}");
        assert!(
            err.to_string()
                .contains("The new password and its confirmation must be identical"),
            "{err}",
        );
    }
}
