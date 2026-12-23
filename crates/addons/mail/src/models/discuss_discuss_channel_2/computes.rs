//! The constraints, the computes and the search methods of the head of
//! `discuss.channel` (`discuss_channel.py:95-512`): the random token, the
//! four SQL-constraint checks, the display name / members / avatar computes
//! and the persona-dependent searches.

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{
    current_persona, db_id, first_id_of_value, format_list, ids_value_list, rec_ids_value, ret_value,
};

/// `group_avatar` (discuss_channel.py:25) — local copy of the module constant
/// of the discuss_discuss_channel unit. INTEGRATION: use
/// `crate::models::discuss_discuss_channel::GROUP_AVATAR` instead once the
/// units merge.
const GROUP_AVATAR: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 530.06 530.06">
<rect width="530.06" height="530.06" fill="#875a7b"/>
<path d="m184.356059,265.030004c-23.740561,0.73266 -43.157922,10.11172 -58.252302,28.136961l-29.455881,0c-12.0169,0 -22.128621,-2.96757 -30.335161,-8.90271s-12.309921,-14.618031 -12.309921,-26.048671c0,-51.730902 9.08582,-77.596463 27.257681,-77.596463c0.87928,0 4.06667,1.53874 9.56217,4.61622s12.639651,6.19167 21.432451,9.34235s17.512401,4.72613 26.158581,4.72613c9.8187,0 19.563981,-1.68536 29.236061,-5.05586c-0.73266,5.4223 -1.0991,10.25834 -1.0991,14.508121c0,20.370061 5.93514,39.127962 17.805421,56.273922zm235.42723,140.025346c0,17.585601 -5.34888,31.470971 -16.046861,41.655892s-24.912861,15.277491 -42.645082,15.277491l-192.122688,0c-17.732221,0 -31.947101,-5.09257 -42.645082,-15.277491s-16.046861,-24.070291 -16.046861,-41.655892c0,-7.7669 0.25653,-15.350691 0.76937,-22.751371s1.53874,-15.387401 3.07748,-23.960381s3.48041,-16.523211 5.82523,-23.850471s5.4955,-14.471411 9.45226,-21.432451s8.49978,-12.89618 13.628841,-17.805421c5.12906,-4.90924 11.393931,-8.82951 18.794611,-11.76037s15.570511,-4.3964 24.509931,-4.3964c1.46554,0 4.61622,1.57545 9.45226,4.72613s10.18492,6.6678 16.046861,10.55136c5.86194,3.88356 13.702041,7.40068 23.520741,10.55136s19.710601,4.72613 29.675701,4.72613s19.857001,-1.57545 29.675701,-4.72613s17.658801,-6.6678 23.520741,-10.55136c5.86194,-3.88356 11.21082,-7.40068 16.046861,-10.55136s7.98672,-4.72613 9.45226,-4.72613c8.93942,0 17.109251,1.46554 24.509931,4.3964s13.665551,6.85113 18.794611,11.76037c5.12906,4.90924 9.67208,10.844381 13.628841,17.805421s7.10744,14.105191 9.45226,21.432451s4.28649,15.277491 5.82523,23.850471s2.56464,16.559701 3.07748,23.960381s0.76937,14.984471 0.76937,22.751371zm-225.095689,-280.710152c0,15.534021 -5.4955,28.796421 -16.486501,39.787422s-24.253401,16.486501 -39.787422,16.486501s-28.796421,-5.4955 -39.787422,-16.486501s-16.486501,-24.253401 -16.486501,-39.787422s5.4955,-28.796421 16.486501,-39.787422s24.253401,-16.486501 39.787422,-16.486501s28.796421,5.4955 39.787422,16.486501s16.486501,24.253401 16.486501,39.787422zm154.753287,84.410884c0,23.300921 -8.24325,43.194632 -24.729751,59.681133s-36.380212,24.729751 -59.681133,24.729751s-43.194632,-8.24325 -59.681133,-24.729751s-24.729751,-36.380212 -24.729751,-59.681133s8.24325,-43.194632 24.729751,-59.681133s36.380212,-24.729751 59.681133,-24.729751s43.194632,8.24325 59.681133,24.729751s24.729751,36.380212 24.729751,59.681133zm126.616325,49.459502c0,11.43064 -4.10338,20.113531 -12.309921,26.048671s-18.318261,8.90271 -30.335161,8.90271l-29.455881,0c-15.094381,-18.025241 -34.511741,-27.404301 -58.252302,-28.136961c11.87028,-17.145961 17.805421,-35.903862 17.805421,-56.273922c0,-4.24978 -0.36644,-9.08582 -1.0991,-14.508121c9.67208,3.3705 19.417361,5.05586 29.236061,5.05586c8.64618,0 17.365781,-1.57545 26.158581,-4.72613s15.936951,-6.26487 21.432451,-9.34235s8.68289,-4.61622 9.56217,-4.61622c18.171861,0 27.257681,25.865561 27.257681,77.596463zm-28.136961,-133.870386c0,15.534021 -5.4955,28.796421 -16.486501,39.787422s-24.253401,16.486501 -39.787422,16.486501s-28.796421,-5.4955 -39.787422,-16.486501s-16.486501,-24.253401 -16.486501,-39.787422s5.4955,-28.796421 16.486501,-39.787422s24.253401,-16.486501 39.787422,-16.486501s28.796421,5.4955 39.787422,16.486501s16.486501,24.253401 16.486501,39.787422z" fill="#ffffff"/>
</svg>"##;

/// `avatar_initials(name)` (discuss_channel.py:31) — local copy of the pure
/// helper of the discuss_discuss_channel unit. INTEGRATION: use
/// `crate::models::discuss_discuss_channel::avatar_initials` instead.
fn avatar_initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    if words.is_empty() {
        return String::new();
    }
    let mut initials = words[0].chars().next().unwrap_or_default().to_string();
    if words.len() > 1 {
        initials.push(words[words.len() - 1].chars().next().unwrap_or_default());
    }
    initials.to_uppercase()
}

/// The background colors of the generated avatars (`COLOR_XL[]` in
/// core/colors/colors.js, avatar_mixin.py:12) — part of the local copy of the
/// avatar-mixin helpers. INTEGRATION: use
/// `odoo_addon_base::models::mixins::avatar_mixin::{AVATAR_BG_COLORS,
/// color_index_from_digest}` instead.
const AVATAR_BG_COLORS: [&str; 32] = [
    "#4EA7F2", "#3188E6", "#056BD9", "#155193", "#A76DBC", "#7F4295", "#6D2387", "#4F1565",
    "#EA6175", "#CE4257", "#982738", "#791B29", "#43C5B1", "#00A78D", "#0E8270", "#105F53",
    "#F4A261", "#F48935", "#BE5D10", "#7D380D", "#8481DD", "#5752D1", "#3A3580", "#26235F",
    "#A4A8B6", "#7E8290", "#545B70", "#3F4250", "#FFD86D", "#FFBC2C", "#C08A16", "#936A12",
];

/// `int(hashed_seed, 16) % len(avatar_bg_colors)` (avatar_mixin.py:13): Python's
/// sha512 digest is 128 hexadecimal digits (512 bits, a big integer); the value
/// modulo 32 is computed by folding the digits — `(a * 16 + d) % m` — which is
/// exact and needs no big integers.
fn color_index_from_digest(digest_hex: &str) -> usize {
    let mut rem: u64 = 0;
    for c in digest_hex.chars() {
        let digit =
            c.to_digit(16).unwrap_or_else(|| panic!("invalid hex digit {c:?} in digest")) as u64;
        rem = (rem * 16 + digit) % AVATAR_BG_COLORS.len() as u64;
    }
    rem as usize
}

/// `get_random_ui_color_from_seed(seed)` — local copy of the avatar-mixin
/// helper of the base addon (the seed-stable UI color of an avatar background).
/// INTEGRATION: use
/// `odoo_addon_base::models::mixins::avatar_mixin::get_random_ui_color_from_seed`.
fn get_random_ui_color_from_seed(seed: &str) -> &'static str {
    // Python: `hashed_seed = sha512(seed.encode()).hexdigest()`
    let hashed_seed = sha512_hex_string(seed.as_bytes());
    AVATAR_BG_COLORS[color_index_from_digest(&hashed_seed)]
}

/// `generate_text_avatar_svg(text, seed)` — local copy of the avatar-mixin
/// helper of the base addon: an SVG avatar showing ``text`` over a
/// ``seed``-stable UI color. INTEGRATION: use
/// `odoo_addon_base::models::mixins::avatar_mixin::generate_text_avatar_svg`.
fn generate_text_avatar_svg(text: &str, seed: &str) -> Value {
    let bgcolor = get_random_ui_color_from_seed(seed);
    let font_size = if text.chars().count() <= 1 { 104 } else { 86 };
    let text_escaped = odoo_tools::misc::html_escape(&Value::from(text));
    let svg = format!(
        concat!(
            "<?xml version='1.0' encoding='UTF-8' ?>",
            "<svg height='180' width='180' xmlns='http://www.w3.org/2000/svg'>",
            "<rect fill='{bgcolor}' height='180' width='180'/>",
            "<text fill='#ffffff' font-size='{font_size}' font-weight='bold' text-anchor='middle' x='90' y='124' font-family='sans-serif'>{text_escaped}</text>",
            "</svg>",
        ),
        bgcolor = bgcolor,
        font_size = font_size,
        text_escaped = text_escaped,
    );
    Value::binary(svg.into_bytes())
}

/// The token alphabet of `_generate_random_token`
/// (discuss_channel.py:100): non-ambiguous characters only (no `l`, `O`, `0`,
/// `1`, which `secrets` avoids for shareability).
const TOKEN_CHARS: &str = "abcdefghijkmnopqrstuvwxyzABCDEFGHIJKLMNPQRSTUVWXYZ23456789";

method! {
    /// `_generate_random_token(self)` — `@api.model` (discuss_channel.py:96):
    /// built to be shared on invitation link. It uses non-ambiguous characters
    /// and it is of a reasonable length: enough to avoid brute force, but short
    /// enough to be shareable easily. This token should not contain
    /// "mail.guest"._cookie_separator value.
    pub async fn _generate_random_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `''.join(choice('abcdefghijkmnopqrstuvwxyzABCDEFGHIJKLMNPQRSTUVWXYZ23456789')
        //             for _i in range(10))` — `secrets.choice` is a CSPRNG draw;
        // `rand::rng()` is the thread-local CSPRNG (ChaCha12).
        use rand::seq::IndexedRandom as _;
        let alphabet: Vec<char> = TOKEN_CHARS.chars().collect();
        let mut rng = rand::rng();
        let token: String = (0..10)
            .filter_map(|_| alphabet.choose(&mut rng).copied())
            .collect();
        let _ = recs;
        Ok(Ret::Value(v!(token)))
    }
}

// ---------------------------------------------------------------------------
// CONSTRAINTS (discuss_channel.py:198-245)
// ---------------------------------------------------------------------------

method! {
    /// `_constraint_from_message_id(self)` — `@api.constrains("from_message_id")`
    /// (discuss_channel.py:199).
    pub async fn _constraint_from_message_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // sudo: discuss.channel - skipping ACL for constraint, more performant
        // and no sensitive information is leaked
        let failing_channels = recs
            .sudo(true)
            .filtered(|c| {
                Box::pin(async move {
                    let from_message_id = c.recs("from_message_id").await?;
                    if from_message_id.is_empty() {
                        return Ok(false);
                    }
                    // `c.from_message_id.res_id not in [c.parent_channel_id.id]
                    //  + c.parent_channel_id.sub_channel_ids.ids`
                    let parent = c.recs("parent_channel_id").await?;
                    let mut allowed: Vec<Value> =
                        vec![parent.id().map(|id| id.to_value()).unwrap_or(Value::Bool(false))];
                    for sub in parent.recs("sub_channel_ids").await?.ids() {
                        allowed.push(sub.to_value());
                    }
                    let res_id = from_message_id.get("res_id").await?;
                    if !allowed.iter().any(|allowed| allowed.py_eq(&res_id)) {
                        return Ok(true);
                    }
                    // `or c.from_message_id.model != "discuss.channel"`
                    Ok(from_message_id.get("model").await?.as_str() != Some("discuss.channel"))
                })
            })
            .await?;
        if !failing_channels.is_empty() {
            let channels = Value::from_vec(failing_channels.mapped("name").await?);
            return Err(OdooError::validation(format!(
                "Cannot create {}: initial message should belong to parent channel or one of its sub-channels.",
                channels.py_repr()
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_constraint_parent_channel_id(self)` —
    /// `@api.constrains("parent_channel_id")` (discuss_channel.py:216).
    pub async fn _constraint_parent_channel_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // sudo: discuss.channel - skipping ACL for constraint, more performant
        // and no sensitive information is leaked
        let failing_channels = recs
            .sudo(true)
            .filtered(|c| {
                Box::pin(async move {
                    let parent = c.recs("parent_channel_id").await?;
                    if parent.is_empty() {
                        return Ok(false);
                    }
                    // `c.parent_channel_id.parent_channel_id`
                    if parent.get("parent_channel_id").await?.is_truthy() {
                        return Ok(true);
                    }
                    let parent_type = parent.get("channel_type").await?;
                    // `c.parent_channel_id.channel_type not in ["channel", "group"]`
                    if parent_type.as_str() != Some("channel") && parent_type.as_str() != Some("group") {
                        return Ok(true);
                    }
                    // `or c.parent_channel_id.channel_type != c.channel_type`
                    Ok(parent_type != c.get("channel_type").await?)
                })
            })
            .await?;
        if !failing_channels.is_empty() {
            let channels = Value::from_vec(failing_channels.mapped("name").await?);
            return Err(OdooError::validation(format!(
                "Cannot create {}: parent should not be a sub-channel and should be of type 'channel' or 'group'. The sub-channel should have the same type as the parent.",
                channels.py_repr()
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_constraint_partners_chat(self)` — `@api.constrains('channel_member_ids')`
    /// (discuss_channel.py:234).
    pub async fn _constraint_partners_chat(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // sudo: discuss.channel - skipping ACL for constraint, more performant
        // and no sensitive information is leaked
        let chats = recs
            .sudo(true)
            .filtered(|ch| {
                let ch = ch.clone();
                Box::pin(async move { Ok(ch.get("channel_type").await?.as_str() == Some("chat")) })
            })
            .await?;
        for ch in chats.iter() {
            if ch.recs("channel_member_ids").await?.len() > 2 {
                return Err(OdooError::validation(
                    "A channel of type 'chat' cannot have more than two users.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_constraint_group_id_channel(self)` —
    /// `@api.constrains('group_public_id', 'group_ids')` (discuss_channel.py:241).
    pub async fn _constraint_group_id_channel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // sudo: discuss.channel - skipping ACL for constraint, more performant
        // and no sensitive information is leaked
        let failing_channels = recs
            .sudo(true)
            .filtered(|channel| {
                let channel = channel.clone();
                Box::pin(async move {
                    if channel.get("channel_type").await?.as_str() == Some("channel") {
                        return Ok(false);
                    }
                    // `and (channel.group_public_id or channel.group_ids)`
                    Ok(channel.get("group_public_id").await?.is_truthy()
                        || channel.get("group_ids").await?.is_truthy())
                })
            })
            .await?;
        if !failing_channels.is_empty() {
            let names: Vec<String> = failing_channels
                .mapped("name")
                .await?
                .iter()
                .map(|name| name.to_string())
                .collect();
            return Err(OdooError::validation(format!(
                "For {}, channel_type should be 'channel' to have the group-based authorization or group auto-subscription.",
                // Python: `', '.join([ch.name for ch in failing_channels])`
                names.join(", ")
            )));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// COMPUTE / INVERSE (discuss_channel.py:249-512)
// ---------------------------------------------------------------------------

method! {
    /// `_compute_display_name(self)` —
    /// `@api.depends("channel_name_member_ids", "name")` (discuss_channel.py:250).
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for channel in recs.iter() {
            let name = channel.get("name").await?;
            if name.is_truthy() {
                channel.set("display_name", name).await?;
                continue;
            }
            // `channel.channel_name_member_ids.mapped(
            //      lambda m: m.partner_id.name or m.guest_id.name)`
            let mut parts: Vec<Value> = Vec::new();
            for member in channel.recs("channel_name_member_ids").await?.iter() {
                let partner = member.recs("partner_id").await?;
                let partner_name = if partner.is_empty() {
                    Value::Bool(false)
                } else {
                    partner.get("name").await?
                };
                let name = if partner_name.is_truthy() {
                    partner_name
                } else {
                    member.recs("guest_id").await?.get("name").await?
                };
                parts.push(name);
            }
            let member_count = channel.get("member_count").await?.to_i64().unwrap_or(0);
            if member_count > 3 {
                let remaining = member_count - 3;
                parts.push(if remaining == 1 {
                    v!("1 other")
                } else {
                    Value::from(format!("{remaining} others"))
                });
            }
            channel.set("display_name", format_list(&parts)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_channel_name_member_ids(self)` —
    /// `@api.depends("channel_member_ids")` (discuss_channel.py:266).
    pub async fn _compute_channel_name_member_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // `self._member_based_naming_channel_types()` — the method of
        // discuss_channel.py:1887 (unit discuss_discuss_channel_3).
        let types = ret_value(
            recs.call("_member_based_naming_channel_types", &[], &Object::new()).await?,
            "_member_based_naming_channel_types",
        )?;
        let to_compute = recs
            .filtered(|c| {
                let types = types.clone();
                Box::pin(async move {
                    let channel_type = c.get("channel_type").await?;
                    Ok(types
                        .as_slice()
                        .unwrap_or_default()
                        .iter()
                        .any(|allowed| allowed.as_str() == channel_type.as_str()))
                })
            })
            .await?;
        recs.difference(&to_compute)?.set("channel_name_member_ids", false).await?;
        if to_compute.is_empty() {
            return Ok(Ret::None);
        }
        let cr = recs.env().cr();
        cr.execute(
            "
            SELECT channel.id, member.id
              FROM discuss_channel channel
      JOIN LATERAL
                (
                   SELECT id
                     FROM discuss_channel_member M
                    WHERE M.channel_id = channel.id
                 ORDER BY id
                    LIMIT 3
                ) as member ON TRUE
             WHERE channel.id IN %s
        ",
            &[Value::Tuple(ids_value_list(&to_compute)?)],
        )
        .await?;
        let mut channel_id_to_member_ids: HashMap<i64, Vec<Value>> = HashMap::new();
        for row in cr.fetchall().await? {
            if let (Some(channel_id), Some(member_id)) =
                (row.first().and_then(Value::as_i64), row.get(1).and_then(Value::as_i64))
            {
                channel_id_to_member_ids.entry(channel_id).or_default().push(Value::Int(member_id));
            }
        }
        for channel in recs.iter() {
            let member_ids = match channel.id() {
                Ok(odoo_orm::identifiers::Id::Db(id)) => channel_id_to_member_ids.get(&id).cloned(),
                _ => None,
            };
            // Python: `channel_id_to_member_ids.get(channel.id)` — a missing
            // key assigns `None` (the falsy value of the field)
            channel
                .set(
                    "channel_name_member_ids",
                    member_ids.map(Value::from_vec).unwrap_or(Value::Bool(false)),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_can_join(self)` — `@api.depends("channel_type", "is_member")`,
    /// `@api.depends_context("uid", "guest")` (discuss_channel.py:294).
    pub async fn _compute_can_join(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for channel in recs.iter() {
            let can_join = !channel.get("is_member").await?.is_truthy()
                && channel.get("channel_type").await?.as_str() != Some("chat");
            channel.set("can_join", can_join).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_can_leave(self)` — `@api.depends("channel_type", "is_member")`,
    /// `@api.depends_context("uid", "guest")` (discuss_channel.py:300).
    pub async fn _compute_can_leave(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for channel in recs.iter() {
            let can_leave = channel.get("is_member").await?.is_truthy()
                && channel.get("channel_type").await?.as_str() != Some("chat");
            channel.set("can_leave", can_leave).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_editable(self)` —
    /// `@api.depends("channel_type", "is_member", "group_public_id")`,
    /// `@api.depends_context("uid", "guest")` (discuss_channel.py:306).
    pub async fn _compute_is_editable(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for channel in recs.iter() {
            let editable = channel.has_access("write").await?;
            channel.set("is_editable", editable).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_avatar_128(self)` — `@api.depends('channel_type',
    /// 'default_display_mode', 'display_name', 'image_128', 'uuid',
    /// 'channel_member_ids.partner_id.image_128',
    /// 'channel_member_ids.partner_id.name')`,
    /// `@api.depends_context('uid', 'guest')` (discuss_channel.py:313).
    pub async fn _compute_avatar_128(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let image = record.get("image_128").await?;
            let avatar = if image.is_truthy() {
                image
            } else {
                // `record._generate_avatar()` — the bytes or `False`
                ret_value(
                    record.call("_generate_avatar", &[], &Object::new()).await?,
                    "_generate_avatar",
                )?
            };
            record.set("avatar_128", avatar).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_avatar_cache_key(self)` — `@api.depends('avatar_128')`,
    /// `@api.depends_context('uid', 'guest')` (discuss_channel.py:319).
    pub async fn _compute_avatar_cache_key(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for channel in recs.iter() {
            let avatar = channel.get("avatar_128").await?;
            let cache_key = if !avatar.is_truthy() {
                v!("no-avatar")
            } else {
                // Python: `sha512(channel.avatar_128).hexdigest()`
                Value::from(sha512_hexdigest(&avatar)?)
            };
            channel.set("avatar_cache_key", cache_key).await?;
        }
        Ok(Ret::None)
    }
}

/// `sha512(data).hexdigest()` — the digest the avatar cache key carries
/// (discuss_channel.py:324). The image value travels as its bytes (the
/// `BinaryBytes` of the Python code); a str-carrying value hashes its UTF-8
/// bytes like `BinaryBytes.encode()` would.
fn sha512_hexdigest(data: &Value) -> OdooResult<String> {
    let bytes: Vec<u8> = match data {
        Value::Binary(bytes) => bytes.to_vec(),
        other => other.to_string().into_bytes(),
    };
    Ok(sha512_hex_string(&bytes))
}

/// `hashlib.sha512(...).hexdigest()` over raw bytes.
fn sha512_hex_string(data: &[u8]) -> String {
    use sha2::{Digest, Sha512};
    let digest = Sha512::digest(data);
    let mut hex = String::with_capacity(2 * digest.len());
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

method! {
    /// `_get_avatar_128_access_token(self)` (discuss_channel.py:326): return a
    /// scoped access token for the `avatar_128` field so guests and other
    /// portal users can fetch the channel avatar without read access.
    ///
    /// :returns: the token string.
    pub async fn _get_avatar_128_access_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // Python: `limited_field_access_token(self, "avatar_128", scope="binary")`
        // — the helper is `odoo_tools::misc::limited_field_access_token`, which
        // takes the `database.secret` config parameter the Python helper reads
        // from `record.env(su=True)`. The secret fetch goes through
        // `ir.config_parameter.get_param` (see the ir_binary port of the base
        // addon); the sha2-style secret plumbing is set up with the base addon
        // at integration.
        let secret = database_secret(recs).await?;
        let token = odoo_tools::misc::limited_field_access_token(
            recs.model_name(),
            db_id(&recs.id()?)?,
            "avatar_128",
            None,
            "binary",
            secret.as_bytes(),
        )?;
        Ok(Ret::Value(v!(token)))
    }
}

/// The `database.secret` config parameter the field-access tokens sign with —
/// the port of the `record.env(su=True)` secret read of the Python helper
/// (the same shape as the base addon's `ir_binary::database_secret`).
/// INTEGRATION: use `odoo_addon_base::...::ir_binary::database_secret`.
pub(super) async fn database_secret(recs: &Records) -> OdooResult<String> {
    let ret = recs
        .model("ir.config_parameter")
        .sudo(true)
        .call("get_param", &[v!("database.secret")], &Object::new())
        .await?;
    match ret {
        Ret::Value(value) => Ok(value.as_str().unwrap_or_default().to_string()),
        _ => Err(OdooError::internal("ir.config_parameter.get_param did not return a value")),
    }
}

method! {
    /// `_generate_avatar(self)` (discuss_channel.py:335): generate the default
    /// avatar shown when no custom image is uploaded.
    ///
    /// The generated content depends on the conversation kind:
    ///
    /// - a meeting (a group meant to be displayed as a full screen video) shows
    ///   the day of month of its creation date;
    /// - a regular group shows a group glyph;
    /// - a channel shows the first initial of its name.
    /// - other conversation kinds defer to the correspondent's avatar.
    ///
    /// :returns: the SVG avatar bytes, or `False` to defer to another avatar.
    pub async fn _generate_avatar(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let channel_type = recs.get("channel_type").await?;
        if channel_type.as_str() != Some("channel") && channel_type.as_str() != Some("group") {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        if channel_type.as_str() == Some("group") {
            if recs.get("default_display_mode").await?.as_str() == Some("video_full_screen") {
                // `str(self.create_date.day) if self.create_date else ""`
                use chrono::Datelike as _;
                let create_date = recs.get("create_date").await?;
                let day = match create_date.as_datetime() {
                    Some(date) => date.day().to_string(),
                    None => String::new(),
                };
                let seed = db_id(&recs.id()?)?.to_string();
                return Ok(Ret::Value(generate_text_avatar_svg(&day, &seed)));
            }
            let seed = db_id(&recs.id()?)?.to_string();
            let bgcolor = get_random_ui_color_from_seed(&seed);
            let avatar = GROUP_AVATAR.replace(r##"fill="#875a7b""##, &format!("fill=\"{bgcolor}\""));
            return Ok(Ret::Value(Value::binary(avatar.into_bytes())));
        }
        let display_name = recs.get("display_name").await?.as_str().unwrap_or_default().to_string();
        let seed = db_id(&recs.id()?)?.to_string();
        // `avatar_initials(self.display_name)[:1]`
        let initial = avatar_initials(&display_name).chars().take(1).collect::<String>();
        Ok(Ret::Value(generate_text_avatar_svg(&initial, &seed)))
    }
}

method! {
    /// `_compute_channel_partner_ids(self)` —
    /// `@api.depends('channel_member_ids.partner_id')` (discuss_channel.py:360).
    pub async fn _compute_channel_partner_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for channel in recs.iter() {
            let partners = channel.recs("channel_member_ids").await?.mapped_recs("partner_id").await?;
            channel.set("channel_partner_ids", rec_ids_value(&partners)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_channel_partner_ids(self)` (discuss_channel.py:364).
    pub async fn _inverse_channel_partner_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut new_members: Vec<Object> = Vec::new();
        let mut outdated = recs.env().model("discuss.channel.member");
        for channel in recs.iter() {
            let current_members = channel.recs("channel_member_ids").await?;
            let partners = channel.recs("channel_partner_ids").await?;
            let partners_new = partners.difference(&current_members.mapped_recs("partner_id").await?)?;
            for partner in partners_new.iter() {
                new_members.push(vals! {
                    "channel_id": channel.id()?.to_value(),
                    "partner_id": partner.id()?.to_value(),
                });
            }
            outdated = outdated
                .union_one(
                    &current_members
                        .filtered(|m| {
                            let partners = partners.clone();
                            Box::pin(async move {
                                // `m.partner_id not in partners` — a member
                                // without partner is never in the partners
                                let partner = m.recs("partner_id").await?;
                                let is_in =
                                    !partner.is_empty() && partners.ids().contains(&partner.id()?);
                                Ok(!is_in)
                            })
                        })
                        .await?,
                )?;
        }
        if !new_members.is_empty() {
            recs.env().model("discuss.channel.member").create(new_members).await?;
        }
        if !outdated.is_empty() {
            outdated.unlink().await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_channel_partner_ids(self, operator, operand)`
    /// (discuss_channel.py:382).
    pub async fn _search_channel_partner_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from_vec([Value::from_vec([
            v!("channel_member_ids"),
            v!("any"),
            Value::from_vec([Value::from_vec([v!("partner_id"), operator.into(), operand])]),
        ])])))
    }
}

/// `_member_indices(self, partners, guests)` (discuss_channel.py:385): the
/// combination string of the member persona ids (`p{pid},g{gid}`), sorted.
pub(super) fn member_indices_impl(partner_ids: &[i64], guest_ids: &[i64]) -> String {
    let mut partners = partner_ids.to_vec();
    partners.sort_unstable();
    let mut guests = guest_ids.to_vec();
    guests.sort_unstable();
    let mut indices: Vec<String> = partners.iter().map(|pid| format!("p{pid}")).collect();
    indices.extend(guests.iter().map(|gid| format!("g{gid}")));
    indices.join(",")
}

method! {
    /// `_member_indices(self, partners, guests)` (discuss_channel.py:385) —
    /// the recordsets travel as their ids (contract §13).
    pub async fn _member_indices(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partners: Value = p.get("partners", Value::Bool(false))?;
        let guests: Value = p.get("guests", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        let partner_ids: Vec<i64> = partners
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_i64)
            .collect();
        let guest_ids: Vec<i64> = guests
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_i64)
            .collect();
        Ok(Ret::Value(v!(member_indices_impl(&partner_ids, &guest_ids))))
    }
}

method! {
    /// `_compute_member_indices(self)` (discuss_channel.py:391) — no depends:
    /// the combination is frozen at creation, a member deleted for history
    /// keeps it.
    pub async fn _compute_member_indices(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let chats = recs
            .filtered(|c| {
                let c = c.clone();
                Box::pin(async move { Ok(c.get("channel_type").await?.as_str() == Some("chat")) })
            })
            .await?;
        recs.difference(&chats)?.set("member_indices", null).await?;
        for chat in chats.iter() {
            let members = chat.recs("channel_member_ids").await?;
            // `chat.member_indices = self._member_indices(members.partner_id,
            //                                       members.guest_id)` — the
            // same-file helper (the ids of the persona recordsets, sorted)
            let partners = members.mapped_recs("partner_id").await?;
            let guests = members.mapped_recs("guest_id").await?;
            chat.set(
                "member_indices",
                member_indices_impl(&partners.int_ids()?, &guests.int_ids()?),
            )
            .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_member(self)` — `@api.depends_context('uid', 'guest')`,
    /// `@api.depends('channel_member_ids')` (discuss_channel.py:400).
    pub async fn _compute_is_member(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for channel in recs.iter() {
            channel
                .set("is_member", channel.get("self_member_id").await?.is_truthy())
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_is_member(self, operator, operand)` (discuss_channel.py:404).
    pub async fn _search_is_member(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _operand: Value = p.get("operand", Value::Null)?;
        p.done()?;
        if operator != "in" {
            return Ok(Ret::None); // Python: NotImplemented
        }
        // Separate query to fetch candidate channels because the sub-select that
        // _search would generate leads psql query plan to take bad decisions. When
        // candidate ids are explicitly given it doesn't need to make (incorrect)
        // guess, at the cost of one extra but fast query. It is expected to return
        // hundreds of channels, a thousand at most, which is acceptable. A "join"
        // would be ideal, but the ORM is currently not able to generate it from
        // the domain.
        let (user, guest) = current_persona(recs).await?;
        let channels = if let Some(guest) = &guest {
            // sudo: discuss.channel - sudo for performance, just checking existence
            guest.sudo(true).recs("channel_ids").await?
        } else if let Some(user) = &user {
            // sudo: discuss.channel - sudo for performance, just checking existence
            user.recs("partner_id").await?.sudo(true).recs("channel_ids").await?
        } else {
            recs.env().model("discuss.channel")
        };
        Ok(Ret::Value(Value::from_vec([Value::from_vec([
            v!("id"),
            v!("in"),
            rec_ids_value(&channels)?,
        ])])))
    }
}

method! {
    /// `_compute_self_member_id(self)` — `@api.depends_context("uid", "guest")`,
    /// `@api.depends("channel_member_ids")` (discuss_channel.py:425).
    pub async fn _compute_self_member_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let read_group_res = ret_value(
            recs.env()
                .model("discuss.channel.member")
                .call(
                    "_read_group",
                    &[Value::from_vec([
                        Value::from_vec([v!("channel_id"), v!("in"), rec_ids_value(recs)?]),
                        Value::from_vec([v!("is_self"), v!("="), v!(true)]),
                    ])],
                    &vals! {"groupby": v!(["channel_id"]), "aggregates": v!(["id:max"])},
                )
                .await?,
            "discuss.channel.member._read_group",
        )?;
        // `{channel: self.env["discuss.channel.member"].browse(member_id)
        //    for channel, member_id in read_group_res}`
        let mut member_by_channel: HashMap<i64, i64> = HashMap::new();
        for row in read_group_res.as_slice().unwrap_or_default() {
            let parts = row.as_slice().unwrap_or_default();
            if let (Some(channel_id), Some(member_id)) =
                (parts.first().and_then(Value::as_i64), parts.get(1).and_then(Value::as_i64))
            {
                member_by_channel.insert(channel_id, member_id);
            }
        }
        for channel in recs.iter() {
            let member_id = match channel.id() {
                Ok(odoo_orm::identifiers::Id::Db(id)) => member_by_channel.get(&id).copied(),
                _ => None,
            };
            channel
                .set("self_member_id", member_id.map(Value::Int).unwrap_or(Value::Bool(false)))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_self_member_id(self, operator, operand)` (discuss_channel.py:435).
    pub async fn _search_self_member_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Null)?;
        p.done()?;
        if !matches!(operator.as_str(), "in" | "any" | "any!") {
            return Ok(Ret::None); // Python: NotImplemented
        }
        let operator = if operator != "any!" { "any" } else { operator.as_str() };
        // Python: `return Domain("channel_member_ids", operator,
        //             [("is_self", "=", True), ("id", "in", operand)])` — the
        // port returns the legacy leaf form.
        Ok(Ret::Value(Value::from_vec([Value::from_vec([
            v!("channel_member_ids"),
            operator.into(),
            Value::from_vec([
                Value::from_vec([v!("is_self"), v!("="), v!(true)]),
                Value::from_vec([v!("id"), v!("in"), operand]),
            ]),
        ])])))
    }
}

method! {
    /// `_compute_can_self_edit_readonly_channel(self)` —
    /// `@api.depends_context("uid", "guest")`, `@api.depends("is_readonly",
    /// "self_member_id.channel_role")` (discuss_channel.py:444).
    pub async fn _compute_can_self_edit_readonly_channel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for channel in recs.iter() {
            // sudo: discuss.channel.member - anyone can have access to their own role
            let role = channel.recs("self_member_id").await?.sudo(true).get("channel_role").await?;
            let is_admin = ret_value(
                recs.env().user().call("_is_admin", &[], &Object::new()).await?,
                "res.users._is_admin",
            )?
            .is_truthy();
            let can_edit = matches!(role.as_str(), Some("admin") | Some("owner")) || is_admin;
            channel.set("can_self_edit_readonly_channel", can_edit).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_invited_member_ids(self)` —
    /// `@api.depends("channel_member_ids.rtc_inviting_session_id")`
    /// (discuss_channel.py:453).
    pub async fn _compute_invited_member_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let read_group_res = ret_value(
            recs.env()
                .model("discuss.channel.member")
                .call(
                    "_read_group",
                    &[Value::from_vec([
                        Value::from_vec([v!("channel_id"), v!("in"), rec_ids_value(recs)?]),
                        Value::from_vec([v!("rtc_inviting_session_id"), v!("!="), Value::Bool(false)]),
                    ])],
                    &vals! {"groupby": v!(["channel_id"]), "aggregates": v!(["id:array_agg"])},
                )
                .await?,
            "discuss.channel.member._read_group",
        )?;
        let mut members_by_channel: HashMap<i64, Value> = HashMap::new();
        for row in read_group_res.as_slice().unwrap_or_default() {
            let parts = row.as_slice().unwrap_or_default();
            if let (Some(channel_id), Some(member_ids)) = (parts.first().and_then(Value::as_i64), parts.get(1)) {
                members_by_channel.insert(channel_id, member_ids.clone());
            }
        }
        for channel in recs.iter() {
            let member_ids = match channel.id() {
                Ok(odoo_orm::identifiers::Id::Db(id)) => members_by_channel.get(&id).cloned(),
                _ => None,
            };
            channel.set("invited_member_ids", member_ids.unwrap_or(Value::Bool(false))).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_meeting_dt(self)` — `@api.depends("call_history_ids.end_dt",
    /// "create_date", "default_display_mode", "parent_channel_id")`
    /// (discuss_channel.py:466): when the meeting hosted by a video call channel
    /// takes place. An ad-hoc meeting ("Start Now") starts when its channel is
    /// created and lasts as long as the call it was started for, and a thread of
    /// a meeting takes place along with the meeting it belongs to.
    pub async fn _compute_meeting_dt(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // sudo: discuss.call.history - when the call of an accessible channel
        // ended is not private
        let calls_by_meeting = recs
            .union_one(&recs.recs("parent_channel_id").await?)?
            .sudo(true)
            .recs("call_history_ids")
            .await?
            .grouped_field("channel_id")
            .await?;
        // `calls_by_meeting.get(meeting, self.env["discuss.call.history"])[:1]`:
        // key the call recordsets by channel id
        let mut calls_by_channel_id: HashMap<i64, Records> = HashMap::new();
        for (_, (key, calls)) in calls_by_meeting.iter() {
            if let Some(channel_id) = key.as_i64() {
                calls_by_channel_id.insert(channel_id, calls.clone());
            }
        }
        for channel in recs.iter() {
            let parent = channel.recs("parent_channel_id").await?;
            let meeting = if parent.is_empty() { channel.clone() } else { parent };
            let is_meeting = meeting.get("default_display_mode").await?.as_str() == Some("video_full_screen");
            let meeting_id = db_id(&meeting.id()?)?;
            let last_call = calls_by_channel_id
                .get(&meeting_id)
                .cloned()
                .unwrap_or_else(|| recs.env().model("discuss.call.history"))
                .at(0)?;
            let create_date = meeting.get("create_date").await?;
            // `channel.meeting_start_dt = is_meeting and meeting.create_date`
            channel
                .set("meeting_start_dt", if is_meeting { create_date.clone() } else { Value::Bool(false) })
                .await?;
            // `channel.meeting_stop_dt = is_meeting and (last_call.end_dt or
            //                                       meeting.create_date)`
            let end_dt = last_call.get("end_dt").await?;
            let stop = if end_dt.is_truthy() { end_dt } else { create_date };
            channel
                .set("meeting_stop_dt", if is_meeting { stop } else { Value::Bool(false) })
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_member_count(self)` — `@api.depends('channel_member_ids')`
    /// (discuss_channel.py:480).
    pub async fn _compute_member_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let read_group_res = ret_value(
            recs.env()
                .model("discuss.channel.member")
                .call(
                    "_read_group",
                    &[Value::from_vec([Value::from_vec([v!("channel_id"), v!("in"), rec_ids_value(recs)?])])],
                    &vals! {"groupby": v!(["channel_id"]), "aggregates": v!(["__count"])},
                )
                .await?,
            "discuss.channel.member._read_group",
        )?;
        let mut member_count_by_channel_id: HashMap<i64, i64> = HashMap::new();
        for row in read_group_res.as_slice().unwrap_or_default() {
            let parts = row.as_slice().unwrap_or_default();
            if let (Some(channel_id), Some(count)) =
                (parts.first().and_then(Value::as_i64), parts.get(1).and_then(Value::as_i64))
            {
                member_count_by_channel_id.insert(channel_id, count);
            }
        }
        for channel in recs.iter() {
            let count = match channel.id() {
                Ok(odoo_orm::identifiers::Id::Db(id)) => {
                    member_count_by_channel_id.get(&id).copied().unwrap_or(0)
                }
                _ => 0,
            };
            channel.set("member_count", count).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_message_count(self)` — `@api.depends("message_ids")`
    /// (discuss_channel.py:487).
    pub async fn _compute_message_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let read_group_res = ret_value(
            recs.env()
                .model("mail.message")
                .call(
                    "_read_group",
                    &[Value::from_vec([
                        Value::from_vec([v!("model"), v!("="), v!("discuss.channel")]),
                        Value::from_vec([v!("res_id"), v!("in"), rec_ids_value(recs)?]),
                        Value::from_vec([
                            v!("message_type"),
                            v!("not in"),
                            v!(["user_notification", "notification"]),
                        ]),
                    ])],
                    &vals! {"groupby": v!(["res_id"]), "aggregates": v!(["__count"])},
                )
                .await?,
            "mail.message._read_group",
        )?;
        let mut message_count_by_channel_id: HashMap<i64, i64> = HashMap::new();
        for row in read_group_res.as_slice().unwrap_or_default() {
            let parts = row.as_slice().unwrap_or_default();
            if let (Some(res_id), Some(count)) =
                (parts.first().and_then(Value::as_i64), parts.get(1).and_then(Value::as_i64))
            {
                message_count_by_channel_id.insert(res_id, count);
            }
        }
        for channel in recs.iter() {
            let count = match channel.id() {
                Ok(odoo_orm::identifiers::Id::Db(id)) => {
                    message_count_by_channel_id.get(&id).copied().unwrap_or(0)
                }
                _ => 0,
            };
            channel.set("message_count", count).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_group_public_id(self)` — `@api.depends("channel_type",
    /// "parent_channel_id.group_public_id")` (discuss_channel.py:500).
    pub async fn _compute_group_public_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let channels = recs
            .filtered(|channel| {
                let channel = channel.clone();
                Box::pin(async move { Ok(channel.get("channel_type").await?.as_str() == Some("channel")) })
            })
            .await?;
        for channel in channels.iter() {
            let parent = channel.recs("parent_channel_id").await?;
            if !parent.is_empty() {
                let parent_group = parent.get("group_public_id").await?;
                channel.set("group_public_id", parent_group).await?;
            } else if !channel.get("group_public_id").await?.is_truthy() {
                let group_user = recs
                    .env()
                    .ref_("base.group_user", true)
                    .await?
                    .ok_or_else(|| OdooError::internal("Missing Record(s): base.group_user"))?;
                channel.set("group_public_id", first_id_of_value(&rec_ids_value(&group_user)?)).await?;
            }
        }
        recs.difference(&channels)?.set("group_public_id", null).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_invitation_url(self)` — `@api.depends('uuid')`
    /// (discuss_channel.py:510).
    pub async fn _compute_invitation_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for channel in recs.iter() {
            let url = format!("/chat/{}/{}", db_id(&channel.id()?)?, channel.get("uuid").await?);
            channel.set("invitation_url", url).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::registry::Registry;

    use super::*;

    /// A `discuss.channel` recordset over a null cursor, with the search
    /// methods installed (no database needed: they only build domains).
    fn channel_fixture(db: &str) -> Records {
        let mut registry = Registry::init(db, Vec::new());
        let mut class = ModelClass::new("discuss.channel", ModelMeta::new("discuss.channel"));
        for method in super::methods_of_computes() {
            install_method(&mut class, method);
        }
        registry.set_model("discuss.channel", Arc::new(class));
        let env = Environment::null_cursor(Arc::new(registry));
        env.model("discuss.channel")
    }

    /// Install `method` at the front of the chain of its name.
    fn install_method(class: &mut odoo_orm::model_class::ModelClass, method: Method) {
        let chain = class
            .methods
            .entry(method.name.to_string())
            .or_insert_with(|| Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new())));
        let mut methods: Vec<Method> = chain.0.iter().map(|m| (**m).clone()).collect();
        methods.insert(0, method);
        *chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods));
    }

    #[test]
    fn test_avatar_initials_of_the_ported_copy() {
        assert_eq!(avatar_initials("John Doe"), "JD");
        assert_eq!(avatar_initials("Jane"), "J");
        assert_eq!(avatar_initials(""), "");
    }

    #[test]
    fn test_member_indices_impl() {
        // `",".join([f"p{pid}" for pid in sorted(partners.ids)]
        //            + [f"g{gid}" for gid in sorted(guests.ids)])`
        assert_eq!(member_indices_impl(&[3, 1, 2], &[5, 4]), "p1,p2,p3,g4,g5");
        assert_eq!(member_indices_impl(&[7], &[]), "p7");
        assert_eq!(member_indices_impl(&[], &[2]), "g2");
        assert_eq!(member_indices_impl(&[], &[]), "");
    }

    #[test]
    fn test_group_avatar_keeps_the_placeholder() {
        assert!(GROUP_AVATAR.contains(r##"fill="#875a7b""##));
    }

    #[test]
    fn test_sha512_hexdigest_matches_the_reference_vectors() {
        // `sha512(b"abc").hexdigest()` — the NIST reference vector
        let digest = sha512_hexdigest(&Value::binary(b"abc".to_vec())).unwrap();
        assert_eq!(digest.len(), 128);
        assert!(
            digest.starts_with("ddaf35a193617abacc417349ae204131"),
            "{digest}"
        );
        // `sha512(b"").hexdigest()`
        let digest = sha512_hexdigest(&Value::binary(Vec::new())).unwrap();
        assert_eq!(
            digest,
            "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce\
             47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
                .replace(char::is_whitespace, "")
        );
        // a str-carrying value hashes its UTF-8 bytes (the BinaryBytes
        // `.encode()` of the Python code)
        let digest = sha512_hexdigest(&v!("abc")).unwrap();
        assert!(digest.starts_with("ddaf35a193617aba"), "{digest}");
    }

    #[test]
    fn test_get_random_ui_color_from_seed_is_seed_stable() {
        // the result is one of the 32 background colors, and the same seed
        // always picks the same one
        let color = get_random_ui_color_from_seed("12");
        assert!(AVATAR_BG_COLORS.contains(&color), "{color}");
        assert_eq!(get_random_ui_color_from_seed("12"), color);
        // the selection follows the digest fold: the seed-stable index of the
        // sha512 digest of the seed
        assert_eq!(
            get_random_ui_color_from_seed("abc"),
            AVATAR_BG_COLORS[color_index_from_digest(&sha512_hex_string(b"abc"))]
        );
        // the fold of the reference digest of b"" (index computed by the same
        // exact modular reduction over the known hex digits)
        let empty_digest = sha512_hex_string(b"");
        assert_eq!(empty_digest.len(), 128);
        assert_eq!(
            color_index_from_digest(&empty_digest),
            AVATAR_BG_COLORS.iter().position(|c| *c == get_random_ui_color_from_seed("")).unwrap()
        );
    }

    #[tokio::test]
    async fn test_generate_random_token_charset_and_length() {
        // Python: `''.join(choice(CHARS) for _i in range(10))` — 10 draws from
        // the non-ambiguous alphabet (`secrets.choice`, CSPRNG)
        let recs = channel_fixture("test_db_channel_random_token");
        let alphabet: Vec<char> = TOKEN_CHARS.chars().collect();
        assert_eq!(alphabet.len(), 58);
        assert!(!TOKEN_CHARS.contains('l'));
        assert!(!TOKEN_CHARS.contains('O'));
        assert!(!TOKEN_CHARS.contains('0'));
        assert!(!TOKEN_CHARS.contains('1'));
        for _ in 0..16 {
            let ret = recs.call("_generate_random_token", &[], &Object::new()).await.unwrap();
            let Ret::Value(token) = ret else { panic!("a token string") };
            let token = token.as_str().expect("a token string");
            assert_eq!(token.chars().count(), 10, "{token}");
            assert!(
                token.chars().all(|c| alphabet.contains(&c)),
                "token {token:?} outside the alphabet"
            );
        }
    }

    #[tokio::test]
    async fn test_search_channel_partner_ids_leaf() {
        let recs = channel_fixture("test_db_channel_search_partners");
        let ret = recs
            .call("_search_channel_partner_ids", &[v!("not in"), v!([1, 2])], &Object::new())
            .await
            .unwrap();
        let Ret::Value(domain) = ret else { panic!("a domain value") };
        // Python: `[('channel_member_ids', 'any',
        //            [('partner_id', operator, operand)])]`
        assert_eq!(
            domain,
            v!([v!(["channel_member_ids", "any", v!([v!(["partner_id", "not in", v!([1, 2])])])])])
        );
    }

    #[tokio::test]
    async fn test_search_self_member_id_leaf() {
        let recs = channel_fixture("test_db_channel_search_self_member");
        // `in` is rewritten into `any`
        let ret = recs.call("_search_self_member_id", &[v!("in"), v!([3])], &Object::new()).await.unwrap();
        let Ret::Value(domain) = ret else { panic!("a domain value") };
        assert_eq!(
            domain,
            v!([v!(["channel_member_ids", "any",
                    v!([v!(["is_self", "=", true]), v!(["id", "in", v!([3])])])])])
        );
        // `any!` is kept
        let ret = recs
            .call("_search_self_member_id", &[v!("any!"), v!([3])], &Object::new())
            .await
            .unwrap();
        let Ret::Value(domain) = ret else { panic!("a domain value") };
        assert_eq!(
            domain,
            v!([v!(["channel_member_ids", "any!",
                    v!([v!(["is_self", "=", true]), v!(["id", "in", v!([3])])])])])
        );
        // another operator: NotImplemented
        let ret = recs.call("_search_self_member_id", &[v!("="), v!(true)], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::None));
    }
}

/// The methods this module ports, for the tests (the registration itself lives
/// in the entry file).
#[cfg(test)]
pub(super) fn methods_of_computes() -> Vec<Method> {
    vec![
        Method::new("_generate_random_token", _generate_random_token).model(),
        Method::new("_constraint_from_message_id", _constraint_from_message_id).constrains(&["from_message_id"]),
        Method::new("_constraint_parent_channel_id", _constraint_parent_channel_id)
            .constrains(&["parent_channel_id"]),
        Method::new("_constraint_partners_chat", _constraint_partners_chat).constrains(&["channel_member_ids"]),
        Method::new("_constraint_group_id_channel", _constraint_group_id_channel)
            .constrains(&["group_public_id", "group_ids"]),
        Method::new("_search_channel_partner_ids", _search_channel_partner_ids),
        Method::new("_member_indices", _member_indices),
        Method::new("_search_is_member", _search_is_member),
        Method::new("_search_self_member_id", _search_self_member_id),
    ]
}
