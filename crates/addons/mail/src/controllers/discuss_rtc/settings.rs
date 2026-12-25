//! Port of `odoo/addons/mail/controllers/discuss/settings.py` (unit
//! mail-ctl-discuss_rtc): `class DiscussSettingsController(Controller)` and
//! its two `@mail_route` routes.
//!
//! The mute computation (`datetime.max`, `fields.Datetime.now() +
//! relativedelta(minutes=...)` and the reset to `False`) is factored into
//! [`mute_until_dt_value`], so the datetime arithmetic is testable without a
//! request.

use std::future::Future;
use std::pin::Pin;

use chrono::NaiveDateTime;

use odoo::prelude::*;
use odoo_orm::fields_temporal::datetime_now;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};
use odoo_tools::date_utils::{add, RelativeDelta};

use super::shared::{browse_scalar, endpoint_of, make_mail_route, rec_ids_value, ret_to_recs};

/// Python `datetime.max` (`datetime(9999, 12, 31, 23, 59, 59, 999999)`),
/// the "muted forever" timestamp.
fn datetime_max() -> NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(9999, 12, 31)
        .expect("datetime.max date is valid")
        .and_time(odoo_tools::date_utils::time_max())
}

/// The value `member.mute_until_dt` takes for the given `minutes`
/// (settings.py:24-29):
///
/// - `-1`: `datetime.max` — mute until the user unmutes;
/// - a non-zero number: `fields.Datetime.now() + relativedelta(minutes=minutes)`;
/// - `0` (falsy): `False` — unmuted.
fn mute_until_dt_value(minutes: i64, now: NaiveDateTime) -> OdooResult<Value> {
    if minutes == -1 {
        Ok(Value::Datetime(datetime_max()))
    } else if minutes != 0 {
        let until = add(now, RelativeDelta::minutes(minutes))?;
        Ok(Value::Datetime(until))
    } else {
        Ok(Value::Bool(false))
    }
}

/// `discuss_mute(self, minutes, channel_id)` (settings.py:13, `@mail_route
/// ("/discuss/settings/mute", methods=["POST"], type="jsonrpc",
/// auth="user")`). Mute notifications for the given number of minutes.
///
/// :param minutes: (integer) number of minutes to mute notifications, -1 means mute until the user unmutes
/// :param channel_id: (integer) id of the discuss.channel record
fn discuss_mute_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let minutes = args.kwargs.int("minutes")?;
        let channel_id = args.kwargs.int("channel_id")?;
        // `channel = request.env["discuss.channel"].browse(channel_id)` — the
        // scalar `browse` maps a falsy id onto the empty recordset
        let channel = browse_scalar(&env, "discuss.channel", channel_id);
        if channel.is_empty() {
            return Err(req.not_found(None));
        }
        // `member = channel._find_or_create_member_for_self()`
        let member = ret_to_recs(
            channel.call("_find_or_create_member_for_self", &[], &Object::new()).await?,
            &env,
            "discuss.channel.member",
        )?;
        if member.is_empty() {
            return Err(req.not_found(None));
        }
        let until = mute_until_dt_value(minutes, datetime_now())?;
        // `member.mute_until_dt = until`
        member.set("mute_until_dt", until).await?;
        // `member._set_cron_for_unmute()`
        member.call("_set_cron_for_unmute", &[], &Object::new()).await?;
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/discuss/settings/mute", methods=["POST"],
/// type="jsonrpc", auth="user")` route of `discuss_mute`.
fn discuss_mute() -> Vec<Route> {
    make_mail_route(
        &["/discuss/settings/mute"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "user"),
        Some(&["minutes", "channel_id"]),
        "<function odoo.addons.mail.controllers.discuss.settings.DiscussSettingsController.discuss_mute>",
        endpoint_of(discuss_mute_endpoint),
    )
}

/// `discuss_custom_notifications(self, custom_notifications, channel_id=None)`
/// (settings.py:33, `@mail_route("/discuss/settings/custom_notifications",
/// methods=["POST"], type="jsonrpc", auth="user")`). Set custom notifications
/// for the given channel or general user settings.
///
/// :param custom_notifications: (false|all|mentions|no_notif) custom notifications to set
/// :param channel_id: (integer) id of the discuss.channel record, if not set, set for res.users.settings
fn discuss_custom_notifications_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let custom_notifications = args.kwargs.req("custom_notifications")?.clone();
        let channel_id = args.kwargs.opt_int("channel_id")?;
        if let Some(channel_id) = channel_id {
            let channel = env
                .model("discuss.channel")
                .search(&v!([v!(["id", "=", channel_id])]), 0, None, None)
                .await?;
            if channel.is_empty() {
                return Err(req.not_found(None));
            }
            // `member = channel._find_or_create_member_for_self()`
            let member = ret_to_recs(
                channel.call("_find_or_create_member_for_self", &[], &Object::new()).await?,
                &env,
                "discuss.channel.member",
            )?;
            if member.is_empty() {
                return Err(req.not_found(None));
            }
            // `member.custom_notifications = custom_notifications`
            member.set("custom_notifications", custom_notifications).await?;
        } else {
            // `user_settings = request.env["res.users.settings"]._find_or_create_for_user(request.env.user)`
            // — the user recordset crosses the dynamic call as its ids
            let user = env.user();
            let user_settings = ret_to_recs(
                env.model("res.users.settings")
                    .call("_find_or_create_for_user", &[rec_ids_value(&user)?], &Object::new())
                    .await?,
                &env,
                "res.users.settings",
            )?;
            if user_settings.is_empty() {
                return Err(req.not_found(None));
            }
            // `user_settings.set_res_users_settings({"channel_notifications": custom_notifications})`
            let mut settings = Object::new();
            settings.insert("channel_notifications".into(), custom_notifications);
            user_settings
                .call("set_res_users_settings", &[Value::Object(settings)], &Object::new())
                .await?;
        }
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/discuss/settings/custom_notifications", methods=["POST"],
/// type="jsonrpc", auth="user")` route of `discuss_custom_notifications`.
fn discuss_custom_notifications() -> Vec<Route> {
    make_mail_route(
        &["/discuss/settings/custom_notifications"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "user"),
        Some(&["custom_notifications", "channel_id"]),
        "<function odoo.addons.mail.controllers.discuss.settings.DiscussSettingsController.discuss_custom_notifications>",
        endpoint_of(discuss_custom_notifications_endpoint),
    )
}

/// The routes of `settings.py`, in the order of the Python decorators.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    routes.extend(discuss_mute());
    routes.extend(discuss_custom_notifications());
    routes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mute arithmetic (settings.py:24-29): `-1` is `datetime.max`, a
    /// non-zero number adds `relativedelta(minutes=...)` to `now`, `0`
    /// (falsy) resets to `False`.
    #[test]
    fn test_mute_until_dt_value() {
        let now = NaiveDateTime::parse_from_str("2026-01-02 10:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
        // minutes = -1 → datetime.max
        let until = mute_until_dt_value(-1, now).unwrap();
        match until {
            Value::Datetime(dt) => {
                assert_eq!(dt.format("%Y-%m-%d %H:%M:%S%.6f").to_string(), "9999-12-31 23:59:59.999999");
            }
            other => panic!("expected a datetime, got {other}"),
        }
        // minutes = 0 → False
        assert_eq!(mute_until_dt_value(0, now).unwrap(), Value::Bool(false));
        // minutes = 30 → now + 30 minutes
        let until = mute_until_dt_value(30, now).unwrap();
        match until {
            Value::Datetime(dt) => assert_eq!(dt.to_string(), "2026-01-02 10:30:00"),
            other => panic!("expected a datetime, got {other}"),
        }
        // a negative duration unmutes in the past too (Python's relativedelta)
        let until = mute_until_dt_value(-30, now).unwrap();
        match until {
            Value::Datetime(dt) => assert_eq!(dt.to_string(), "2026-01-02 09:30:00"),
            other => panic!("expected a datetime, got {other}"),
        }
    }

    /// `datetime_max` is Python's `datetime.max`.
    #[test]
    fn test_datetime_max() {
        assert_eq!(datetime_max().to_string(), "9999-12-31 23:59:59.999999");
    }

    /// The route metadata against the Python decorators (both `@mail_route`,
    /// `type="jsonrpc"`, `auth="user"`).
    #[test]
    fn defs_route_metadata() {
        let routes = defs();
        assert_eq!(routes.len(), 2);
        let get = |path: &str| routes.iter().find(|route| route.path == path);

        // @mail_route("/discuss/settings/mute", methods=["POST"], type="jsonrpc", auth="user")
        let route = get("/discuss/settings/mute").expect("mute route");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, odoo_http::routing_map::RouteType::JsonRpc));
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::User));
        assert_eq!(route.cors, None);

        // @mail_route("/discuss/settings/custom_notifications", methods=["POST"], type="jsonrpc", auth="user")
        let route = get("/discuss/settings/custom_notifications").expect("custom_notifications route");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, odoo_http::routing_map::RouteType::JsonRpc));
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::User));
    }
}
