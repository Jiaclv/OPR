//! Port of `odoo/addons/base/models/res_device.py` (unit base-ir-http).
//!
//! `res.device.log` is the audit trail of the sessions/devices a user
//! connected from; `res.device` and `res.session` are SQL views over it (one
//! row per device, resp. per session identifier). The device bookkeeping of
//! the session (`_devices`, fingerprints) is `odoo_http::session`; the current
//! request is `odoo_http::root::request()`.
//!
//! Not carried by the model description (no slot yet): `_rec_names_search` of
//! `res.device.log` and the two `models.Index` declarations
//! (`_composite_idx`, `_revoked_idx`) -- see the status file.

use std::collections::HashSet;
use std::sync::Arc;

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::prelude::*;
use odoo_http::root;
use odoo_http::session::{collapse_ip_address, logout, session_store, update_device, STORED_SESSION_BYTES};
use odoo_tools::sql::{drop_view_if_exists, CursorSqlExt, SQL, SqlArg};

/// `_logger = logging.getLogger(__name__)`.
fn _device_logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base.models.res_device")
}

/// The `INSERT` of one device log (`insert_device_log`), placeholders and all
/// (`SQL(..., **info)`).
const INSERT_DEVICE_LOG_SQL: &str = "\
    INSERT INTO res_device_log (session_identifier, user_id, ip_address, user_agent, country, city, first_activity, last_activity, revoked)
    VALUES (%(session_identifier)s, %(user_id)s, %(ip_address)s, %(user_agent)s, %(country)s, %(city)s, %(first_activity)s, %(last_activity)s, %(revoked)s)";

/// The soft GC of `_gc_device_log`: keep the most recent log of every
/// (session, ip, user agent) triple.
const GC_DEVICE_LOG_SQL: &str = "\
    DELETE FROM res_device_log log1
    USING res_device_log log2
    WHERE
        log1.session_identifier = log2.session_identifier
        AND log1.user_agent = log2.user_agent
        AND log1.ip_address = log2.ip_address
        AND log1.last_activity < log2.last_activity";

/// `res.device._query`: deduplicate logs to keep only the most recent one for
/// each device.
const RES_DEVICE_QUERY_SQL: &str = "\
    SELECT
        L1.id,
        L1.session_identifier,
        L1.user_id,
        L1.ip_address,
        L1.user_agent,
        L1.country,
        L1.city,
        L1.first_activity,
        L1.last_activity,
        L1.revoked
    FROM res_device_log L1
    WHERE
        L1.revoked IS NOT TRUE
        AND NOT ( EXISTS (
            SELECT 1
            FROM
                res_device_log L2
            WHERE
                L2.user_id = L1.user_id
                AND L2.session_identifier = L1.session_identifier
                AND L2.ip_address = L1.ip_address
                AND L2.user_agent = L1.user_agent
                AND L2.id > L1.id
                AND L2.revoked IS NOT TRUE
        ))";

/// `res.session._query`: a `res.session` record is represented with the most
/// recent device for a given `session_identifier`.
const RES_SESSION_QUERY_SQL: &str = "\
    SELECT
        D1.id,
        D1.session_identifier,
        D1.user_id,
        D1.last_activity,
        D1.revoked
    FROM res_device D1
    WHERE
        NOT ( EXISTS (
            SELECT 1
            FROM
                res_device D2
            WHERE
                D2.user_id = D1.user_id
                AND D2.session_identifier = D1.session_identifier
                AND D2.id > D1.id
        ))";

/// `res.device.__mobile_platform`.
const MOBILE_PLATFORMS: [&str; 7] =
    ["android", "iphone", "ipad", "ipod", "blackberry", "windows phone", "webos"];

/// `datetime.fromtimestamp(ts)`: a naive local datetime (`Value::Datetime`).
fn datetime_from_timestamp(timestamp: i64) -> Value {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|dt| Value::Datetime(dt.with_timezone(&chrono::Local).naive_local()))
        .unwrap_or(null)
}

/// `str.capitalize`: the first character upper, the rest lower.
fn capitalize(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => format!(
            "{}{}",
            first.to_uppercase().collect::<String>(),
            chars.as_str().to_lowercase()
        ),
        None => String::new(),
    }
}

/// The body of `insert_device_log`: the INSERT of the device log row.
async fn insert_device_log(cr: &Cursor, info: &Object) -> OdooResult<()> {
    cr.execute_sql(&SQL::format_named(INSERT_DEVICE_LOG_SQL, info)?).await?;
    _device_logger().info(format!(
        "User {} inserts device log: {} - {} - {}",
        info.get("user_id").and_then(Value::to_i64).unwrap_or(0),
        info.get("session_identifier").and_then(Value::as_str).unwrap_or(""),
        info.get("ip_address").and_then(Value::as_str).unwrap_or(""),
        info.get("user_agent").and_then(Value::as_str).unwrap_or(""),
    ));
    Ok(())
}

/// The `insert_device_log_in_new_cursor` hook: insert through a fresh
/// read-write cursor of the registry.
fn make_insert_hook(
    registry: Arc<odoo_orm::registry::Registry>,
    info: Arc<Object>,
) -> impl FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = OdooResult<()>> + Send>> {
    move || {
        Box::pin(async move {
            let cr = registry.cursor(false).await?;
            insert_device_log(&cr, &info).await
        })
    }
}

/// `res.device.log` (a `models.Model`): the device log of the sessions.
pub struct ResDeviceLog;

impl ModelDef for ResDeviceLog {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.device.log").description("Device Log").rec_name("session_identifier")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // Fields that identify a session
            FieldDef::char("session_identifier").string("Session Identifier").required(true).index(true),
            FieldDef::integer("user_id").string("User").required(true).index(true),
            // Fields that identify a device for a given session (comes from the
            // HTTP request information)
            FieldDef::char("ip_address").string("IP Address").required(true),
            FieldDef::char("user_agent").string("User Agent").required(true),
            // Store the country and city as this data may change over time for the same IP address
            FieldDef::char("country").string("Country"),
            FieldDef::char("city").string("City"),
            // Fields that represent the device's activity
            FieldDef::datetime("first_activity").string("First Activity").required(true),
            FieldDef::datetime("last_activity").string("Last Activity").required(true).index(true),
            // Field that determine the "status" of the session/device on disk
            FieldDef::boolean("revoked")
                .string("Revoked")
                .help("If True, the session file corresponding to this device no longer exists on the filesystem."),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_update_device", _update_device).model(),
            Method::new("_gc_device_log", _gc_device_log).autovacuum(true),
            Method::new("__update_revoked", __update_revoked).autovacuum(true),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model _update_device(self, request)`: Must be called when we want
    /// to update the device for the current request. Passage through this
    /// method must leave a "trace" in the session.
    ///
    /// :param request: Request or WebsocketRequest object
    ///
    /// The port's `session::check` calls this method without the request (a
    /// `Request` cannot cross `Records::call`): the current request is the
    /// task-local one.
    async fn _update_device(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _request: Option<Value> = p.opt("request")?;
        p.done()?;
        let request = root::request_opt()
            .ok_or_else(|| OdooError::internal("_update_device needs the current request"))?;
        let mut session = request.session();
        let Some(device) = update_device(&mut session, &request)? else {
            return Ok(Ret::None);
        };
        // update_device worked on a copy of the session: hand it back
        request.set_session(session.clone());

        let user_id = session.uid_opt();
        let session_identifier: String = session.sid().chars().take(STORED_SESSION_BYTES).collect();
        let info = vals! {
            "session_identifier": session_identifier,
            "user_id": user_id.map(Value::from).unwrap_or(null),
            "ip_address": device.ip_address,
            "user_agent": device.user_agent.chars().take(1024).collect::<String>(),  // Truncate very long user-agent
            "country": device.country.clone().map(Value::from).unwrap_or(null),  // TODO (v20): remove backward compatibility by forcing the key
            "city": device.city.clone().map(Value::from).unwrap_or(null),  // TODO (v20): remove backward compatibility by forcing the key
            "first_activity": datetime_from_timestamp(device.first_activity),
            "last_activity": datetime_from_timestamp(device.last_activity.unwrap_or(device.first_activity)),
            "revoked": Value::from(false),
        };

        // insert_device_log_in_new_cursor(): a new read-write cursor of the
        // registry (the hook runs twice: on post-commit and on post-rollback)
        let registry = Arc::clone(recs.env().registry());
        let hook_info = Arc::new(info.clone());

        let cr = recs.env().cr().clone();
        if cr.is_readonly() {
            // Python: `if module.current_test and self.env.cr.readonly:` -- the
            // test branch (rollback the readonly cursor, insert right away in
            // a new rw cursor) needs `odoo.modules.module.current_test`
            // (unit modules-loading); the request path is the post-commit hook.
            cr.postcommit.add(make_insert_hook(Arc::clone(&registry), Arc::clone(&hook_info)));
        } else {
            insert_device_log(&cr, &info).await?;
        }
        cr.postrollback.add(make_insert_hook(registry, hook_info));

        session_store().save(&request.session())?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@api.autovacuum _gc_device_log(self)`: Soft GC (keep the last device
    /// log even if the session file no longer exists on the filesystem) and
    /// Hard GC (delete device logs if the last activity has been exceeded by
    /// a defined number of days).
    async fn _gc_device_log(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut query = SQL::new(GC_DEVICE_LOG_SQL)?;
        if let Some(cron_lastcall) = recs.env().context().get("lastcall").filter(|value| value.is_truthy()) {
            query = SQL::format(
                "%s AND log2.last_activity >= %s",
                [SqlArg::Sql(query), SqlArg::Value(cron_lastcall.clone())],
            )?;
        }
        // Hard GC:
        // Delete device logs if the last activity has been exceeded by a defined
        // number of days (ensure the session file no longer exists on the filesystem)
        let retention_days = match recs
            .model("ir.config_parameter")
            .call("get_int", &[v!("base.res_device_log_retention_days")], &Object::new())
            .await?
        {
            Ret::Value(value) => value.to_i64().unwrap_or(0),
            _ => 0,
        };
        if retention_days != 0 {
            let max_last_activity = recs.env().cr().now().await? - chrono::Duration::days(retention_days);
            query = SQL::format(
                "%s OR (log1.revoked IS TRUE AND log1.last_activity < %s)",
                [SqlArg::Sql(query), SqlArg::Value(Value::Datetime(max_last_activity))],
            )?;
        }
        recs.env().cr().execute_sql(&query).await?;
        _device_logger().info(format!(
            "GC device logs delete {} entries",
            recs.env().cr().rowcount().await
        ));
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@api.autovacuum __update_revoked(self)`: Set the field ``revoked`` to
    /// ``True`` for ``res.device.log`` for which the session file no longer
    /// exists on the filesystem.
    async fn __update_revoked(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let batch_size = 100_000;
        let mut offset: i64 = 0;

        loop {
            let max_inactivity =
                odoo_http::session::get_session_max_inactivity(Some(recs.env())).await?;
            let domain = v!([
                v!(["revoked", "=", false]),
                v!(["last_activity", "<", Value::Datetime(
                    chrono::Local::now().naive_local() - chrono::Duration::seconds(max_inactivity),
                )]),
            ]);
            let candidate_device_log_ids = match recs
                .model("res.device.log")
                .call(
                    "search_fetch",
                    &[],
                    &vals! {
                        "domain": domain,
                        "fields": v!(["session_identifier"]),
                        "order": "id",
                        "limit": batch_size,
                        "offset": offset,
                    },
                )
                .await?
            {
                Ret::Records(records) => records,
                _ => return Err(OdooError::internal("search_fetch() did not return a recordset")),
            };
            if candidate_device_log_ids.is_empty() {
                break;
            }
            offset += batch_size;
            let identifiers = candidate_device_log_ids.mapped("session_identifier").await?;
            let identifier_set: HashSet<String> = identifiers
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            let revoked_session_identifiers =
                session_store().get_missing_session_identifiers(identifier_set.iter().map(String::as_str));
            if revoked_session_identifiers.is_empty() {
                continue;
            }
            let to_revoke = candidate_device_log_ids
                .filtered(|candidate| {
                    let revoked_session_identifiers = revoked_session_identifiers.clone();
                    Box::pin(async move {
                        let identifier = candidate.get("session_identifier").await?;
                        Ok(identifier
                            .as_str()
                            .is_some_and(|identifier| revoked_session_identifiers.contains(identifier)))
                    })
                })
                .await?;
            to_revoke.write(vals! {"revoked": true}).await?;
            recs.env().cr().commit().await?;
            offset -= to_revoke.len() as i64;
        }
        Ok(Ret::None)
    }
}

/// `res.device` (a `models.Model` over a SQL view): one row per device.
pub struct ResDevice;

impl ResDevice {
    /// `_query` (a Python property): the SQL view of the devices. The port
    /// carries it as an associated function (properties are not model
    /// methods); `init` reads it, and the ORM's SQL-view support reads it the
    /// same way once wired (unit orm-search, `_as_query`).
    pub fn _query() -> OdooResult<SQL> {
        SQL::new(RES_DEVICE_QUERY_SQL)
    }
}

impl ModelDef for ResDevice {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.device").description("Device").order("last_activity desc").auto(false)
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("session_identifier").string("Session identifier").readonly(true),
            FieldDef::many2one("user_id", "res.users").string("User").readonly(true),
            FieldDef::char("ip_address").string("IP Address").readonly(true),
            FieldDef::char("country").string("Country").readonly(true),
            FieldDef::char("city").string("City").readonly(true),
            FieldDef::char("user_agent").string("User Agent").readonly(true),
            FieldDef::datetime("first_activity").string("First Activity").readonly(true),
            FieldDef::datetime("last_activity").string("Last Activity").readonly(true),
            FieldDef::boolean("revoked").string("Revoked").readonly(true),
            FieldDef::char("platform").string("Platform").compute("_compute_device_info").readonly(true),
            FieldDef::char("browser").string("Browser").compute("_compute_device_info").readonly(true),
            FieldDef::char("browser_version")
                .string("Browser Version")
                .compute("_compute_device_info")
                .readonly(true),
            FieldDef::char("browser_language")
                .string("Browser Language")
                .compute("_compute_device_info")
                .readonly(true),
            FieldDef::char("device_type").string("Type").compute("_compute_device_info").readonly(true),
            FieldDef::boolean("is_current").string("Current").compute("_compute_is_current").readonly(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_is_current", device_compute_is_current),
            Method::new("_compute_device_info", _compute_device_info),
            Method::new("init", init),
        ]
    }
}

odoo_orm::method! {
    /// `_compute_is_current(self)`: whether the device is the one of the
    /// current request.
    async fn device_compute_is_current(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Some(request) = root::request_opt() else {
            // Python: `if not request or not hasattr(request, 'httprequest')`
            for device in recs.iter() {
                device.set("is_current", false).await?;
            }
            return Ok(Ret::None);
        };
        let session_identifier: String = request.session_id().chars().take(STORED_SESSION_BYTES).collect();
        let ip_address = collapse_ip_address(&request.remote_addr().unwrap_or_default());
        let user_agent = request.httprequest().header("user-agent").unwrap_or_default();
        for device in recs.iter() {
            let matches = device.get("session_identifier").await?.as_str() == Some(session_identifier.as_str())
                && device.get("ip_address").await?.as_str() == Some(ip_address.as_str())
                && device.get("user_agent").await?.as_str() == Some(user_agent.as_str());
            device.set("is_current", matches).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_device_info(self)`: the platform, browser, version, language
    /// and type parsed out of the user agent
    /// (`odoo.tools._vendor.useragents.UserAgent._parser`).
    async fn _compute_device_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for device in recs.iter() {
            let user_agent = device.get("user_agent").await?;
            // Python: `self.__user_agent_parser(device.user_agent)` -- the
            // shared parser of `UserAgent::new`
            let parsed = odoo_tools::useragents::UserAgent::new(user_agent.as_str().unwrap_or_default());
            let platform = parsed.platform;
            let browser = parsed.browser;
            let browser_version = parsed.version;
            let browser_language = parsed.language;
            let platform = platform.unwrap_or("Unknown");
            device.set("platform", platform).await?;
            device.set("browser", browser.unwrap_or("Unknown")).await?;
            device.set(
                "browser_version",
                browser_version.clone().unwrap_or_else(|| "Unknown".to_string()),
            )
            .await?;
            device.set(
                "browser_language",
                browser_language.unwrap_or_else(|| "Unknown".to_string()),
            )
            .await?;
            let device_type =
                if platform != "Unknown" && MOBILE_PLATFORMS.contains(&platform) { "mobile" } else { "computer" };
            device.set("device_type", device_type).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `init(self)`: (re)create the SQL view of the model.
    async fn init(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let table = recs.class().table();
        // tools.drop_view_if_exists(self.env.cr, self._table)
        drop_view_if_exists(recs.env().cr(), &table).await?;
        // self.env.cr.execute(SQL('CREATE OR REPLACE VIEW %s AS (%s)',
        //     SQL.identifier(self._table), self._query))
        let view = SQL::format(
            "CREATE OR REPLACE VIEW %s AS (%s)",
            [SqlArg::Sql(SQL::identifier(&table)?), SqlArg::Sql(ResDevice::_query()?)],
        )?;
        recs.env().cr().execute_sql(&view).await?;
        Ok(Ret::None)
    }
}

/// `res.session` (a `models.Model` over a SQL view, `_inherit = ['res.device']`):
/// one row per session identifier.
pub struct ResSession;

impl ResSession {
    /// `_query` (a Python property): the SQL view of the sessions.
    pub fn _query() -> OdooResult<SQL> {
        SQL::new(RES_SESSION_QUERY_SQL)
    }
}

impl ModelDef for ResSession {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta { inherit: vec!["res.device".into()], ..ModelMeta::new("res.session") }
            .description("Session")
            .order("last_activity desc")
            .auto(false)
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::one2many("device_ids", "res.device", "")
                .string("Devices")
                .compute("_compute_session_info")
                .readonly(true),
            FieldDef::char("ip_address").string("IP Address").compute("_compute_session_info").readonly(true),
            FieldDef::char("user_agent").string("User Agent").compute("_compute_session_info").readonly(true),
            FieldDef::char("country").string("Country").compute("_compute_session_info").readonly(true),
            FieldDef::char("city").string("City").compute("_compute_session_info").readonly(true),
            FieldDef::datetime("first_activity")
                .string("First Activity")
                .compute("_compute_session_info")
                .readonly(true),
            FieldDef::boolean("is_current").string("Current").compute("_compute_is_current").readonly(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_is_current", session_compute_is_current),
            Method::new("_compute_session_info", _compute_session_info),
            Method::new("_compute_display_name", _compute_display_name),
            Method::new("_order_field_to_sql", _order_field_to_sql).private(),
            // @check_identity -- the decorator of res_users.py (unit
            // base-res-users-2) wraps the method: the credential verification
            // runs before the body. The port has no decorator flag yet (see
            // the status file).
            Method::new("revoke", revoke),
            Method::new("_revoke", _revoke).private(),
        ]
    }
}

odoo_orm::method! {
    /// `_compute_is_current(self)`: whether the session is the one of the
    /// current request.
    async fn session_compute_is_current(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Some(request) = root::request_opt() else {
            // Python: `if not request:`
            for session in recs.iter() {
                session.set("is_current", false).await?;
            }
            return Ok(Ret::None);
        };
        let session_identifier: String = request.session_id().chars().take(STORED_SESSION_BYTES).collect();
        for session in recs.iter() {
            let matches =
                session.get("session_identifier").await?.as_str() == Some(session_identifier.as_str());
            session.set("is_current", matches).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_session_info(self)`: the device of the session (the most
    /// recent log, the current one when it is the request's) and its fields.
    async fn _compute_session_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let session_identifiers = recs.mapped("session_identifier").await?;
        let groups = match recs
            .model("res.device")
            .call(
                "_read_group",
                &[],
                &vals! {
                    "domain": v!([v!(["session_identifier", "in", Value::from_vec(session_identifiers)])]),
                    "groupby": v!(["session_identifier", "user_id"]),
                    "aggregates": v!(["id:recordset"]),
                },
            )
            .await?
        {
            Ret::Value(groups) => groups,
            _ => return Err(OdooError::internal("res.device._read_group() did not return a value")),
        };
        // session_map[(session_identifier, user.id)] = the devices of the
        // group, most recent first
        let mut session_map: std::collections::HashMap<(String, i64), Vec<i64>> = std::collections::HashMap::new();
        for row in groups.as_slice().unwrap_or(&[]) {
            let Some(row) = row.as_slice() else {
                return Err(OdooError::internal("res.device._read_group() returned a malformed row"));
            };
            let identifier = row.first().and_then(Value::as_str).unwrap_or_default().to_string();
            let user_value = row.get(1).cloned().unwrap_or(null);
            let user_id = user_value
                .to_i64()
                .or_else(|| user_value.idx(0).and_then(Value::to_i64))
                .unwrap_or(0);
            let device_ids: Vec<i64> = row
                .get(2)
                .and_then(Value::as_slice)
                .map(|ids| ids.iter().filter_map(Value::to_i64).collect())
                .unwrap_or_default();
            session_map.insert((identifier, user_id), device_ids);
        }

        for session in recs.iter() {
            let identifier = session.get("session_identifier").await?.as_str().unwrap_or_default().to_string();
            let user_id = session.recs("user_id").await?.ids()[0].as_i64().unwrap_or(0);
            let device_ids = session_map
                .get(&(identifier.clone(), user_id))
                .cloned()
                .unwrap_or_default();
            let devices = recs.env().model("res.device").browse(device_ids);
            // the devices sorted by last activity, most recent first
            let device_ids = devices.sorted(Some("last_activity"), true).await?;
            session.set("device_ids", Value::from_vec(device_ids.ids().iter().map(Id::to_value))).await?;

            // If a `res.session` record exists, there is at least one `res.device` record
            let mut last_device = device_ids.iter().next().unwrap_or_else(|| devices.browse(()));
            if session.get("is_current").await?.is_truthy() {
                // The user will see the information for the device he is
                // currently using, even if there are more recent logs for
                // another device.
                let current = device_ids
                    .clone()
                    .filtered(|device| {
                        Box::pin(async move {
                            let is_current = device.get("is_current").await?;
                            Ok(is_current.is_truthy())
                        })
                    })
                    .await?;
                if !current.is_empty() {
                    last_device = current.iter().next().unwrap_or_else(|| devices.browse(()));
                }
            }
            session.set("ip_address", last_device.get("ip_address").await?).await?;
            session.set("user_agent", last_device.get("user_agent").await?).await?;
            session.set("country", last_device.get("country").await?).await?;
            session.set("city", last_device.get("city").await?).await?;
            // session.first_activity = min(device_ids.mapped('first_activity'))
            let activities = device_ids.mapped("first_activity").await?;
            let first_activity = activities
                .iter()
                .min_by(|a, b| a.py_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
                .cloned()
                .unwrap_or(null);
            session.set("first_activity", first_activity).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_display_name(self)`: `"{platform} {browser}"`, capitalized.
    async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for session in recs.iter() {
            let platform = session.get("platform").await?.to_string();
            let browser = session.get("browser").await?.to_string();
            session
                .set(
                    "display_name",
                    format!("{} {}", capitalize(&platform), capitalize(&browser)),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_order_field_to_sql(self, table, field_expr, direction, nulls)`: the
    /// `is_current` field sorts the current session first.
    ///
    /// The Python override returns a `SQL` object, which cannot travel
    /// through the calling convention (`Ret`); the base implementation runs
    /// through `super()` unchanged.
    async fn _order_field_to_sql(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: Value = p.get("table", null)?;
        let field_expr: String = p.get("field_expr", String::new())?;
        let direction: Value = p.get("direction", null)?;
        let nulls: Value = p.get("nulls", null)?;
        p.done()?;
        if field_expr == "is_current" {
            if let Some(request) = root::request_opt().filter(|request| !request.session_id().is_empty()) {
                let session_identifier: String =
                    request.session_id().chars().take(STORED_SESSION_BYTES).collect();
                let _ = (table, direction, nulls);
                // Python: `return SQL('session_identifier = %s DESC', session_identifier)`
                todo!(
                    "TODO(port): res_device.py:324 returns SQL('session_identifier = %s DESC', \
                     {session_identifier:?}) -- SQL cannot cross Ret (integrator: an SQL channel \
                     for the order overrides)"
                );
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `@check_identity revoke(self)`: revoke the sessions (their session
    /// files and device logs). The `check_identity` decorator of res_users.py
    /// (unit base-res-users-2) wraps the method; the port has no decorator
    /// flag yet.
    async fn revoke(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        self::_revoke(recs, args, kwargs, cx).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_revoke(self)`: the body of `revoke`.
    async fn _revoke(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let env = recs.env();
        // session_identifiers = list(set(self.mapped('session_identifier')))
        let identifiers = recs.mapped("session_identifier").await?;
        let session_identifiers: HashSet<String> = identifiers
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        session_store().delete_from_identifiers(session_identifiers.iter().map(String::as_str));
        let ids: Vec<Value> = identifiers.clone();
        let domain = v!([
            v!(["session_identifier", "in", Value::from(ids)]),
            v!(["revoked", "=", false]),
        ]);
        let revoked_devices =
            env.model("res.device.log").sudo(true).search(&domain, 0, None, None).await?;
        revoked_devices.write(vals! {"revoked": true}).await?;
        _device_logger().info(format!(
            "User {} revokes devices ({})",
            env.uid(),
            session_identifiers.iter().cloned().collect::<Vec<_>>().join(", ")
        ));

        let must_logout = recs
            .clone()
            .filtered(|session| {
                Box::pin(async move {
                    let is_current = session.get("is_current").await?;
                    Ok(is_current.is_truthy())
                })
            })
            .await?;
        if !must_logout.is_empty() {
            let request = root::request_opt()
                .ok_or_else(|| OdooError::internal("revoking the current session needs the request"))?;
            let mut session = request.session();
            logout(&mut session, true).await?;
            request.set_session(session);
        }
        Ok(Ret::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo::sql_db::mogrify_named;
    use odoo_orm::environments::Environment;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::MethodChain;
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    /// A minimal single-threaded executor for the async fixtures (the futures
    /// of these tests never wait on I/O).
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        loop {
            match future.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(output) => return output,
                std::task::Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    /// The `INSERT` renders with psycopg2 semantics: every `%(name)s` finds
    /// its value in `info`.
    #[test]
    fn insert_device_log_sql_renders() {
        let info = vals! {
            "session_identifier": "abcd1234",
            "user_id": 2,
            "ip_address": "127.0.0.1",
            "user_agent": "Mozilla/5.0",
            "country": "Belgium",
            "city": "Grand-Rosiere",
            "first_activity": Value::Datetime(
                chrono::NaiveDateTime::parse_from_str("2026-12-21 10:00:00", "%Y-%m-%d %H:%M:%S").unwrap(),
            ),
            "last_activity": Value::Datetime(
                chrono::NaiveDateTime::parse_from_str("2026-12-21 11:00:00", "%Y-%m-%d %H:%M:%S").unwrap(),
            ),
            "revoked": Value::from(false),
        };
        let rendered = mogrify_named(INSERT_DEVICE_LOG_SQL, &info).unwrap();
        assert!(rendered.contains("INSERT INTO res_device_log"), "{rendered}");
        assert!(rendered.contains("'abcd1234'"), "{rendered}");
        assert!(rendered.contains("2"), "{rendered}");
        assert!(rendered.contains("'Mozilla/5.0'"), "{rendered}");
        // psycopg2 renders Python bools as `true` / `false`
        assert!(rendered.contains("false"), "{rendered}");
        // every placeholder got a value: no leftover `%(...)s`
        assert!(!rendered.contains("%("), "{rendered}");
    }

    /// The INSERT fails loudly when a key is missing (the `info` dict is
    /// complete by construction).
    #[test]
    fn insert_device_log_sql_needs_every_key() {
        let info = vals! {"session_identifier": "x"};
        assert!(mogrify_named(INSERT_DEVICE_LOG_SQL, &info).is_err());
    }

    /// The SQL views keep the exact text of the Python `_query` properties.
    #[test]
    fn device_query_sql_text() {
        let sql = ResDevice::_query().unwrap().into_parts().0;
        assert_eq!(sql, RES_DEVICE_QUERY_SQL);
        assert!(sql.contains("FROM res_device_log L1"));
        assert!(sql.contains("L2.revoked IS NOT TRUE"));
    }

    #[test]
    fn session_query_sql_text() {
        let sql = ResSession::_query().unwrap().into_parts().0;
        assert_eq!(sql, RES_SESSION_QUERY_SQL);
        assert!(sql.contains("FROM res_device D1"));
    }

    /// `_gc_device_log` composes the DELETE with the cron filter and the
    /// retention clause (`SQL('%s AND ...')` composition renders).
    #[test]
    fn gc_device_log_sql_composition() {
        let base = SQL::new(GC_DEVICE_LOG_SQL).unwrap();
        let composed = SQL::format(
            "%s AND log2.last_activity >= %s",
            [SqlArg::Sql(base.clone()), SqlArg::Value(v!("2026-12-21 00:00:00"))],
        )
        .unwrap();
        let (code, params) = composed.sql_tuple();
        assert!(code.contains("DELETE FROM res_device_log log1"), "{code}");
        assert!(code.ends_with("AND log2.last_activity >= %s"), "{code}");
        assert_eq!(params.len(), 1);

        let composed = SQL::format(
            "%s OR (log1.revoked IS TRUE AND log1.last_activity < %s)",
            [SqlArg::Sql(composed), SqlArg::Value(Value::Datetime(
                chrono::NaiveDateTime::parse_from_str("2026-12-20 00:00:00", "%Y-%m-%d %H:%M:%S").unwrap(),
            ))],
        )
        .unwrap();
        let (code, params) = composed.sql_tuple();
        assert!(code.contains("OR (log1.revoked IS TRUE"), "{code}");
        assert_eq!(params.len(), 2);
    }

    /// Add `method` to the chain of its name (`first`: the most-derived end).
    fn chain_push(chains: &mut Vec<(String, Vec<Method>)>, method: Method, first: bool) {
        if let Some((_, bucket)) = chains.iter_mut().find(|(name, _)| *name == method.name) {
            if first {
                bucket.insert(0, method);
            } else {
                bucket.push(method);
            }
        } else {
            chains.push((method.name.to_string(), vec![method]));
        }
    }

    /// A fixture class composed from a `ModelDef`: its fields and methods,
    /// plus the BaseModel method chains (the field access and dispatch resolve
    /// through them without a database) and the log-access columns.
    fn fixture_class(model: &(impl ModelDef + ?Sized)) -> Arc<odoo_orm::model_class::ModelClass> {
        let meta = model.meta();
        let name = meta.name.clone().expect("fixture model has a _name");
        let log_access = meta.log_access;
        let mut class = odoo_orm::model_class::ModelClass::new(name.clone(), meta);
        let mut fields: Vec<odoo_orm::fields::FieldDef> = Vec::new();
        fields.push(odoo_orm::fields::FieldDef::id());
        if log_access {
            // the log-access columns the composition of a defining class adds
            // (models.py:304-313)
            fields.extend(odoo_orm::model_classes::magic_log_access_fields());
        }
        fields.extend(model.fields());
        for mut field in fields {
            // the composition step of the registry (fields.rs): the field
            // carries its model name (the cache keys are per model)
            let field_name = field.name.clone();
            field.setup_attrs(&name, &field_name);
            class.fields.insert(field.name.clone(), field);
        }
        // the base chains are the last implementations of the MRO; the unit's
        // methods are the most-derived ones
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in odoo_orm::models::base_model_methods() {
            chain_push(&mut chains, method, false);
        }
        for method in model.methods() {
            chain_push(&mut chains, method, true);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        Arc::new(class)
    }

    /// `_compute_device_info` parses the user agent
    /// (expectations generated with the vendored werkzeug parser).
    #[test]
    fn compute_device_info() {
        let mut registry = Registry::init("test_db_res_device", Vec::new());
        let class = fixture_class(&ResDevice);
        registry.set_model("res.device", class.clone());
        // the comodel of the user_id field and of the log fields
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), FieldDef::id());
        registry.set_model("res.users", Arc::new(users));
        let env = Environment::null_cursor(Arc::new(registry));
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        block_on(recs.set(
            "user_agent",
            "Mozilla/5.0 (Linux; Android 13; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36",
        )).unwrap();
        block_on(recs.call("_compute_device_info", &[], &Object::new())).unwrap();
        block_on(async {
            assert_eq!(recs.get("platform").await.unwrap().as_str(), Some("android"));
            assert_eq!(recs.get("browser").await.unwrap().as_str(), Some("chrome"));
            assert_eq!(recs.get("browser_version").await.unwrap().as_str(), Some("120.0.0.0"));
            assert_eq!(recs.get("browser_language").await.unwrap().as_str(), Some("13"));
            assert_eq!(recs.get("device_type").await.unwrap().as_str(), Some("mobile"));
        });

        // a desktop user agent: computer, unknown language
        block_on(recs.set(
            "user_agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
        )).unwrap();
        block_on(recs.call("_compute_device_info", &[], &Object::new())).unwrap();
        block_on(async {
            assert_eq!(recs.get("platform").await.unwrap().as_str(), Some("windows"));
            assert_eq!(recs.get("device_type").await.unwrap().as_str(), Some("computer"));
            assert_eq!(recs.get("browser_language").await.unwrap().as_str(), Some("Unknown"));
        });

        // an unparsable user agent: everything Unknown
        block_on(recs.set("user_agent", "curl/8.0.1")).unwrap();
        block_on(recs.call("_compute_device_info", &[], &Object::new())).unwrap();
        block_on(async {
            assert_eq!(recs.get("platform").await.unwrap().as_str(), Some("Unknown"));
            assert_eq!(recs.get("browser").await.unwrap().as_str(), Some("Unknown"));
            assert_eq!(recs.get("device_type").await.unwrap().as_str(), Some("computer"));
        });
    }

    /// `capitalize` matches Python's `str.capitalize`.
    #[test]
    fn capitalize_matches_python() {
        assert_eq!(capitalize("chrome"), "Chrome");
        assert_eq!(capitalize("CHROME"), "Chrome");
        assert_eq!(capitalize("cHRome"), "Chrome");
        assert_eq!(capitalize(""), "");
        assert_eq!(capitalize("x"), "X");
    }

    /// `datetime_from_timestamp` is a naive local datetime like Python's
    /// `datetime.fromtimestamp`.
    #[test]
    fn from_timestamp_is_local_naive() {
        let value = datetime_from_timestamp(1_760_000_000);
        let Value::Datetime(dt) = value else { panic!("expected a datetime") };
        let expected = chrono::DateTime::from_timestamp(1_760_000_000, 0)
            .unwrap()
            .with_timezone(&chrono::Local)
            .naive_local();
        assert_eq!(dt, expected);
    }

    /// `init` builds the CREATE VIEW of the `_query` (the drop + create pair,
    /// rendered without executing -- the detached cursor cannot run it).
    #[test]
    fn init_builds_the_view() {
        let rendered = SQL::format(
            "CREATE OR REPLACE VIEW %s AS (%s)",
            [SqlArg::Sql(SQL::identifier("res_device").unwrap()), SqlArg::Sql(ResDevice::_query().unwrap())],
        )
        .unwrap();
        let (code, params) = rendered.into_parts();
        // `SQL.identifier` quotes the table name
        assert!(code.starts_with("CREATE OR REPLACE VIEW \"res_device\" AS ("), "{code}");
        assert!(code.ends_with(')'), "{code}");
        assert!(params.is_empty());
    }
}
