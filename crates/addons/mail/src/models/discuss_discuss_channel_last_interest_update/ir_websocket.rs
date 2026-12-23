//! Port of `odoo/addons/mail/models/discuss/ir_websocket.py` (unit
//! mail-mdl-discuss_discuss_channel_last_interest_update): the discuss
//! extension of `ir.websocket`, which handles the discuss-specific bus
//! channels (channels in particular).

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;
use regex::Regex;

use super::{database_secret, db_id, rec_ids_value, ret_records};

/// `r'discuss\.channel_(\d+)'` (ir_websocket.py:31).
static DISCUSS_CHANNEL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"discuss\.channel_(\d+)").expect("valid regex"));

/// `channel.split("_")[1]` (ir_websocket.py:21): the token part of a
/// `mail.guest_<token>` bus channel name (the dot is not a separator, so this
/// is the text after the first underscore).
fn guest_token_from_channel(channel: &str) -> &str {
    channel.split('_').nth(1).unwrap_or_default()
}

/// `channel.rsplit("_", 2)` (ir_websocket.py:26): split at the last two
/// underscores, left-to-right.
fn rsplit_two(channel: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = channel;
    for _ in 0..2 {
        match rest.rfind('_') {
            Some(index) => {
                parts.push(&rest[index + 1..]);
                rest = &rest[..index];
            }
            None => break,
        }
    }
    parts.push(rest);
    parts.reverse();
    parts
}

/// `cid, token = int(split_str[1]), split_str[2] if len(split_str) == 3 else None`
/// (ir_websocket.py:27): the `(category id, token)` of a
/// `discuss.category_<id>[_<token>]` bus channel name. `int()` raises
/// `ValueError` on a non-numeric id, like Python.
fn parse_discuss_category_channel(channel: &str) -> OdooResult<(i64, Option<String>)> {
    let parts = rsplit_two(channel);
    let cid = parts
        .get(1)
        .and_then(|part| part.parse::<i64>().ok())
        .ok_or_else(|| {
            OdooError::internal(format!(
                "ValueError: invalid literal for int() with base 10: {:?}",
                parts.get(1).copied().unwrap_or_default()
            ))
        })?;
    let token = if parts.len() == 3 {
        Some(parts[2].to_string())
    } else {
        None
    };
    Ok((cid, token))
}

/// `class IrWebsocket(models.AbstractModel)` (ir_websocket.py:9):
/// `_inherit = "ir.websocket"` — a pure extension. Override to handle discuss
/// specific features (channel in particular).
pub struct IrWebsocket;

impl ModelDef for IrWebsocket {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.websocket"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // def _build_bus_channel_list(self, channels) (ir_websocket.py:14)
            Method::new("_build_bus_channel_list", _build_bus_channel_list),
        ]
    }
}

method! {
    /// `_build_bus_channel_list(self, channels)` (ir_websocket.py:14).
    pub async fn _build_bus_channel_list(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let channels_value: Value = p.get("channels", Value::Null)?;
        p.done()?;
        // Python: `channels = list(channels)  # do not alter original list`
        let mut channels: Vec<Value> = channels_value
            .as_slice()
            .map(<[Value]>::to_vec)
            .ok_or_else(|| OdooError::internal("_build_bus_channel_list expects a list of channels"))?;
        // Python: `discuss_channel_ids = list(); discuss_category_id_token_map = {}`
        let mut discuss_channel_ids: Vec<i64> = Vec::new();
        let mut discuss_category_id_token_map: Vec<(i64, Option<String>)> = Vec::new();
        // `self = self.with_context(guest=guest)` — the port keeps the current
        // recordset in a local binding
        let mut current = recs.clone();
        for channel in channels_value.as_slice().expect("checked above") {
            let Some(channel_str) = channel.as_str() else { continue };
            if channel_str.starts_with("mail.guest_") {
                // Python: `channels.remove(channel)` — the first equal element
                if let Some(position) = channels.iter().position(|item| item.py_eq(channel)) {
                    channels.remove(position);
                }
                // Python: `guest = self.env["mail.guest"]._get_guest_from_token(channel.split("_")[1])`
                let token = guest_token_from_channel(channel_str);
                let guest = ret_records(
                    current
                        .model("mail.guest")
                        .call("_get_guest_from_token", &[Value::from(token)], &Object::new())
                        .await?,
                    recs,
                    "mail.guest._get_guest_from_token",
                )?;
                // Python: `if guest: self = self.with_context(guest=guest)`
                if !guest.is_empty() {
                    let mut context = Object::new();
                    context.insert("guest".to_string(), rec_ids_value(&guest)?);
                    current = current.with_context(ContextReplace(context));
                }
            }
            if channel_str.starts_with("discuss.category_") {
                if let Some(position) = channels.iter().position(|item| item.py_eq(channel)) {
                    channels.remove(position);
                }
                let (cid, token) = parse_discuss_category_channel(channel_str)?;
                // Python: `if token or not discuss_category_id_token_map.get(cid):`
                let known = discuss_category_id_token_map
                    .iter()
                    .find(|(key, _)| *key == cid)
                    .map(|(_, token)| token.clone());
                if token.is_some() || known.is_none() {
                    if let Some(entry) = discuss_category_id_token_map.iter_mut().find(|(key, _)| *key == cid) {
                        entry.1 = token;
                    } else {
                        discuss_category_id_token_map.push((cid, token));
                    }
                }
            }
            // Python: `match = re.findall(r'discuss\.channel_(\d+)', channel)` — the
            // first match is used (`match[0]`)
            if let Some(captures) = DISCUSS_CHANNEL_RE.captures(channel_str) {
                if let Some(position) = channels.iter().position(|item| item.py_eq(channel)) {
                    channels.remove(position);
                }
                if let Some(id) = captures.get(1).and_then(|m| m.as_str().parse::<i64>().ok()) {
                    discuss_channel_ids.push(id);
                }
            }
        }
        // Python: `guest = self.env["mail.guest"]._get_guest_from_context(); if guest: channels.append(guest)`
        let guest = ret_records(
            current.model("mail.guest").call("_get_guest_from_context", &[], &Object::new()).await?,
            recs,
            "mail.guest._get_guest_from_context",
        )?;
        if !guest.is_empty() {
            channels.push(rec_ids_value(&guest)?);
        }
        // Python: `domain = ["|", ("is_member", "=", True), ("id", "in", discuss_channel_ids)]`
        let domain = Value::from_vec([
            v!("|"),
            v!(["is_member", "=", true]),
            v!(["id", "in", Value::from_vec(discuss_channel_ids.into_iter().map(Value::Int).collect::<Vec<_>>())]),
        ]);
        // Python: `all_user_channels = self.env["discuss.channel"].search(domain)`
        let all_user_channels = current.model("discuss.channel").search(&domain, 0, None, None).await?;
        // Python: `internal_specific_channels = [(c, "internal_users") for c in all_user_channels
        //          if not self.env.user.share]`
        let is_share = current.env().user().get("share").await?.is_truthy();
        let mut internal_specific_channels: Vec<Value> = Vec::new();
        if !is_share {
            for c in all_user_channels.iter() {
                internal_specific_channels.push(Value::Tuple(vec![Value::Int(db_id(&c.id()?)?), v!("internal_users")]));
            }
        }
        // Python: `channels.extend([*all_user_channels, *internal_specific_channels])`
        for c in all_user_channels.iter() {
            channels.push(Value::Int(db_id(&c.id()?)?));
        }
        channels.extend(internal_specific_channels);
        // Python: `discuss_categories = self.env["discuss.category"].browse(discuss_category_id_token_map.keys())`
        let category_ids: Vec<i64> = discuss_category_id_token_map.iter().map(|(id, _)| *id).collect();
        let discuss_categories = current.model("discuss.category").browse(category_ids);
        // Python: `allowed_discuss_categories = discuss_categories.filtered(lambda category:
        //     (discuss_category_id_token_map[category.id] and verify_limited_field_access_token(
        //         category, "id", discuss_category_id_token_map[category.id], scope="bus.channel"))
        //     or category.has_access("read"))`
        let secret = database_secret(&current).await?;
        // the predicate closure owns its captures: the HRTB of `filtered` makes
        // the future outlive the local borrows, so the (small) token map and
        // secret are cloned per invocation
        let token_map = discuss_category_id_token_map.clone();
        let secret = secret.as_bytes().to_vec();
        let allowed_discuss_categories = discuss_categories
            .filtered(move |category| {
                let token_map = token_map.clone();
                let secret = secret.clone();
                Box::pin(async move {
                    let category_id = db_id(&category.id()?)?;
                    let token = token_map
                        .iter()
                        .find(|(key, _)| *key == category_id)
                        .map(|(_, token)| token.clone())
                        .unwrap_or_default();
                    let allowed_by_token = match token {
                        Some(token) if !token.is_empty() => odoo_tools::misc::verify_limited_field_access_token(
                            category.model_name(),
                            category_id,
                            "id",
                            &token,
                            "bus.channel",
                            secret.as_slice(),
                        )?,
                        _ => false,
                    };
                    if allowed_by_token {
                        return Ok(true);
                    }
                    Ok(category.has_access("read").await?)
                })
            })
            .await?;
        // Python: `channels.extend(allowed_discuss_categories)`
        for category in allowed_discuss_categories.iter() {
            channels.push(Value::Int(db_id(&category.id()?)?));
        }
        // Python: `return super()._build_bus_channel_list(channels)`
        cx.call_super(&current, &[Value::from_vec(channels)], kwargs).await
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = IrWebsocket;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.websocket".to_string()]);
        let methods = IrWebsocket.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_build_bus_channel_list"]);
    }

    #[test]
    fn test_guest_token_from_channel() {
        // `"mail.guest_abc".split("_")[1]` — the dot is not a separator
        assert_eq!(guest_token_from_channel("mail.guest_abc"), "abc");
        assert_eq!(guest_token_from_channel("mail.guest_"), "");
        assert_eq!(guest_token_from_channel("mail.guest"), "");
    }

    #[test]
    fn test_parse_discuss_category_channel() {
        // `channel.rsplit("_", 2)` with and without a token
        assert_eq!(
            parse_discuss_category_channel("discuss.category_5_tok").unwrap(),
            (5, Some("tok".to_string()))
        );
        assert_eq!(
            parse_discuss_category_channel("discuss.category_42").unwrap(),
            (42, None)
        );
        // `int()` on a non-numeric part raises ValueError in Python
        assert!(parse_discuss_category_channel("discuss.category_abc").is_err());
    }
}
