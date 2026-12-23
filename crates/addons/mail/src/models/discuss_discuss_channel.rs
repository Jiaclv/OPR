//! Port of `odoo/addons/mail/models/discuss/discuss_channel.py` lines 1-82
//! and the head of `class DiscussChannel(models.Model)` (lines 85-195)
//! (unit mail-mdl-discuss_discuss_channel): the module constants, the four
//! channel predicates, `avatar_initials`, and the class head of
//! `discuss.channel` — meta attributes, class attributes, every field and the
//! SQL constraints.
//!
//! The methods of `discuss.channel` are ported by the later units:
//! `discuss_channel_2.rs` ports discuss_channel.py:85-1579 (the methods whose
//! `def` lies in that range) and `discuss_channel_3.rs` the rest of the file.
//!
//! Python class attributes with no `ModelMeta` equivalent (kept as the
//! associated constants below, for the integrator, like `mail_thread.rs` does):
//! `_mail_flat_thread`, `_mail_post_access` and `_mail_message_reaction_access`
//! (the `mail.thread` options). `MAX_BOUNCE_LIMIT` is a plain class attribute.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::records::Records;
use odoo_orm::table_objects::TableObject;

/// `group_avatar` (discuss_channel.py:25): the SVG avatar drawn on generated
/// group avatars — the `fill="#875a7b"` placeholder is replaced by the
/// seed-stable UI color.
pub const GROUP_AVATAR: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 530.06 530.06">
<rect width="530.06" height="530.06" fill="#875a7b"/>
<path d="m184.356059,265.030004c-23.740561,0.73266 -43.157922,10.11172 -58.252302,28.136961l-29.455881,0c-12.0169,0 -22.128621,-2.96757 -30.335161,-8.90271s-12.309921,-14.618031 -12.309921,-26.048671c0,-51.730902 9.08582,-77.596463 27.257681,-77.596463c0.87928,0 4.06667,1.53874 9.56217,4.61622s12.639651,6.19167 21.432451,9.34235s17.512401,4.72613 26.158581,4.72613c9.8187,0 19.563981,-1.68536 29.236061,-5.05586c-0.73266,5.4223 -1.0991,10.25834 -1.0991,14.508121c0,20.370061 5.93514,39.127962 17.805421,56.273922zm235.42723,140.025346c0,17.585601 -5.34888,31.470971 -16.046861,41.655892s-24.912861,15.277491 -42.645082,15.277491l-192.122688,0c-17.732221,0 -31.947101,-5.09257 -42.645082,-15.277491s-16.046861,-24.070291 -16.046861,-41.655892c0,-7.7669 0.25653,-15.350691 0.76937,-22.751371s1.53874,-15.387401 3.07748,-23.960381s3.48041,-16.523211 5.82523,-23.850471s5.4955,-14.471411 9.45226,-21.432451s8.49978,-12.89618 13.628841,-17.805421c5.12906,-4.90924 11.393931,-8.82951 18.794611,-11.76037s15.570511,-4.3964 24.509931,-4.3964c1.46554,0 4.61622,1.57545 9.45226,4.72613s10.18492,6.6678 16.046861,10.55136c5.86194,3.88356 13.702041,7.40068 23.520741,10.55136s19.710601,4.72613 29.675701,4.72613s19.857001,-1.57545 29.675701,-4.72613s17.658801,-6.6678 23.520741,-10.55136c5.86194,-3.88356 11.21082,-7.40068 16.046861,-10.55136s7.98672,-4.72613 9.45226,-4.72613c8.93942,0 17.109251,1.46554 24.509931,4.3964s13.665551,6.85113 18.794611,11.76037c5.12906,4.90924 9.67208,10.844381 13.628841,17.805421s7.10744,14.105191 9.45226,21.432451s4.28649,15.277491 5.82523,23.850471s2.56464,16.559701 3.07748,23.960381s0.76937,14.984471 0.76937,22.751371zm-225.095689,-280.710152c0,15.534021 -5.4955,28.796421 -16.486501,39.787422s-24.253401,16.486501 -39.787422,16.486501s-28.796421,-5.4955 -39.787422,-16.486501s-16.486501,-24.253401 -16.486501,-39.787422s5.4955,-28.796421 16.486501,-39.787422s24.253401,-16.486501 39.787422,-16.486501s28.796421,5.4955 39.787422,16.486501s16.486501,24.253401 16.486501,39.787422zm154.753287,84.410884c0,23.300921 -8.24325,43.194632 -24.729751,59.681133s-36.380212,24.729751 -59.681133,24.729751s-43.194632,-8.24325 -59.681133,-24.729751s-24.729751,-36.380212 -24.729751,-59.681133s8.24325,-43.194632 24.729751,-59.681133s36.380212,-24.729751 59.681133,-24.729751s43.194632,8.24325 59.681133,24.729751s24.729751,36.380212 24.729751,59.681133zm126.616325,49.459502c0,11.43064 -4.10338,20.113531 -12.309921,26.048671s-18.318261,8.90271 -30.335161,8.90271l-29.455881,0c-15.094381,-18.025241 -34.511741,-27.404301 -58.252302,-28.136961c11.87028,-17.145961 17.805421,-35.903862 17.805421,-56.273922c0,-4.24978 -0.36644,-9.08582 -1.0991,-14.508121c9.67208,3.3705 19.417361,5.05586 29.236061,5.05586c8.64618,0 17.365781,-1.57545 26.158581,-4.72613s15.936951,-6.26487 21.432451,-9.34235s8.68289,-4.61622 9.56217,-4.61622c18.171861,0 27.257681,25.865561 27.257681,77.596463zm-28.136961,-133.870386c0,15.534021 -5.4955,28.796421 -16.486501,39.787422s-24.253401,16.486501 -39.787422,16.486501s-28.796421,-5.4955 -39.787422,-16.486501s-16.486501,-24.253401 -16.486501,-39.787422s5.4955,-28.796421 16.486501,-39.787422s24.253401,-16.486501 39.787422,-16.486501s28.796421,5.4955 39.787422,16.486501s16.486501,24.253401 16.486501,39.787422z" fill="#ffffff"/>
</svg>"##;

/// `avatar_initials(name)` (discuss_channel.py:31): build the initials shown on
/// a generated avatar from a display name.
///
/// The first letter of the first and of the last word are used (a single word
/// yields a single letter), so `"John Doe"` becomes `"JD"`.
///
/// :param name: the display name to derive the initials from.
/// :returns: the uppercased initials (empty string if no name).
pub fn avatar_initials(name: &str) -> String {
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

/// `is_channel(channel)` (discuss_channel.py:48): predicate to filter channels
/// for which the channel type is 'channel'.
///
/// :returns: whether the channel type is 'channel'.
pub async fn is_channel(channel: &Records) -> OdooResult<bool> {
    Ok(channel.get("channel_type").await?.as_str() == Some("channel"))
}

/// `is_videocall(channel)` (discuss_channel.py:57): predicate to filter the
/// channels hosting a video call meeting.
///
/// :returns: whether the channel is displayed as a full screen video call.
pub async fn is_videocall(channel: &Records) -> OdooResult<bool> {
    Ok(channel.get("default_display_mode").await?.as_str() == Some("video_full_screen"))
}

/// `is_meeting(channel)` (discuss_channel.py:66): predicate to filter the
/// channels a meeting takes place in, its threads included.
///
/// :returns: whether the channel hosts a video call meeting or is a thread of
/// one.
pub async fn is_meeting(channel: &Records) -> OdooResult<bool> {
    Ok(is_videocall(channel).await? || channel.get("parent_channel_id").await?.is_truthy())
}

/// `is_channel_or_group(channel)` (discuss_channel.py:75): predicate to filter
/// channels for which the channel type is either 'channel' or 'group'.
///
/// :returns: whether the channel type is 'channel' or 'group'.
pub async fn is_channel_or_group(channel: &Records) -> OdooResult<bool> {
    let channel_type = channel.get("channel_type").await?;
    Ok(channel_type.as_str() == Some("channel") || channel_type.as_str() == Some("group"))
}

/// `class DiscussChannel(models.Model)` (discuss_channel.py:85): the discussion
/// channels of Discuss (`discuss.channel`).
pub struct DiscussChannel;

impl DiscussChannel {
    /// `_mail_flat_thread = False` (discuss_channel.py:88): threads are
    /// supported, no parent is forced.
    pub const MAIL_FLAT_THREAD: bool = false;
    /// `_mail_post_access = 'read'` (discuss_channel.py:89): reading the
    /// channel is enough to post on it.
    pub const MAIL_POST_ACCESS: &'static str = "read";
    /// `_mail_message_reaction_access = "read"` (discuss_channel.py:90).
    pub const MAIL_MESSAGE_REACTION_ACCESS: &'static str = "read";
    /// `MAX_BOUNCE_LIMIT = 10` (discuss_channel.py:93): the number of bounces
    /// after which a member is unsubscribed.
    pub const MAX_BOUNCE_LIMIT: i64 = 10;
}

impl ModelDef for DiscussChannel {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'discuss.channel'`, `_description = 'Discussion Channel'`,
        // `_inherit = ["mail.thread", "bus.sync.mixin"]` — a new model
        // inheriting two mixins (mail_thread.rs uses the same struct form).
        let meta = ModelMeta {
            inherit: vec!["mail.thread".into(), "bus.sync.mixin".into()],
            ..ModelMeta::new("discuss.channel").description("Discussion Channel")
        };
        // The SQL constraints (discuss_channel.py:168-195); the object names
        // are the class attribute names without their leading underscore
        // (TableObject `__set_name__`), like mail_message_2.rs does.
        meta.sql_constraint(SqlConstraint::new(
            "from_message_id_unique", // `_from_message_id_unique`
            "UNIQUE(from_message_id)",
            "Messages can only be linked to one sub-channel",
        ))
        .index(TableObject::unique_index(
            "member_indices_unique", // `_member_indices_unique`
            "(member_indices) WHERE channel_type = 'chat'",
            "A chat should have unique member combination.",
        ))
        .sql_constraint(SqlConstraint::new(
            "member_indices_channel_check", // `_member_indices_channel_check`
            "CHECK(channel_type = 'chat' OR member_indices IS NULL)",
            "Only chat should have member indices.",
        ))
        .sql_constraint(SqlConstraint::new(
            "member_indices_chat_check", // `_member_indices_chat_check`
            "CHECK(channel_type != 'chat' OR member_indices IS NOT NULL AND trim(member_indices) <> '')",
            "A chat must have member indices.",
        ))
        .sql_constraint(SqlConstraint::new(
            "uuid_unique", // `_uuid_unique`
            "UNIQUE(uuid)",
            "The channel UUID must be unique",
        ))
        .sql_constraint(SqlConstraint::new(
            "group_public_id_check", // `_group_public_id_check`
            "CHECK (channel_type = 'channel' OR group_public_id IS NULL)",
            "Group authorization and group auto-subscription are only supported on channels.",
        ))
        .sql_constraint(SqlConstraint::new(
            "readonly_channel_type_check", // `_readonly_channel_type_check`
            "CHECK (is_readonly IS NOT TRUE OR channel_type = 'channel')",
            "Only channels can be read-only.",
        ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // description (discuss_channel.py:102-167)
            FieldDef::char("name").string("Name").required(true),
            FieldDef::boolean("active")
                .default(v!(true))
                .help("Set active to false to hide the channel without removing it."),
            FieldDef::boolean("can_join").string("Can Join").compute("_compute_can_join"),
            FieldDef::boolean("can_leave").string("Can Leave").compute("_compute_can_leave"),
            FieldDef::selection(
                "channel_type",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("chat".to_string(), "Chat".to_string()),
                    ("channel".to_string(), "Channel".to_string()),
                    ("group".to_string(), "Group Chat".to_string()),
                ]),
            )
            .string("Conversation Type")
            .required(true)
            .default(v!("channel"))
            .readonly(true)
            .help("Chat is private and unique between 2 persons. Group is private among invited persons. Channel can be freely joined (depending on its configuration)."),
            FieldDef::boolean("is_editable").string("Is Editable").compute("_compute_is_editable"),
            FieldDef::boolean("is_readonly")
                .string("Read-only")
                .help("Only admins are allowed to post messages in a read-only channel."),
            FieldDef::selection(
                "default_display_mode",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("video_full_screen".to_string(), "Full screen video".to_string()),
                ]),
            )
            .string("Default Display Mode")
            .help("Determines how the channel will be displayed by default when opening it from its invitation link. No value means display text (no voice/video)."),
            FieldDef::text("description").string("Description"),
            FieldDef::image("image_128")
                .string("Image")
                .image_option("max_width", 128)
                .image_option("max_height", 128),
            FieldDef::image("avatar_128")
                .string("Avatar")
                .image_option("max_width", 128)
                .image_option("max_height", 128)
                .compute("_compute_avatar_128"),
            FieldDef::char("avatar_cache_key").compute("_compute_avatar_cache_key"),
            FieldDef::many2one("discuss_category_id", "discuss.category")
                .string("Category")
                .ondelete("set null")
                .index(true),
            FieldDef::many2many("channel_partner_ids", "res.partner", "", "", "")
                .string("Partners")
                .compute("_compute_channel_partner_ids")
                .inverse("_inverse_channel_partner_ids")
                .search("_search_channel_partner_ids"),
            FieldDef::one2many("channel_member_ids", "discuss.channel.member", "channel_id")
                .string("Members"),
            FieldDef::char("member_indices")
                .compute("_compute_member_indices")
                .precompute(true)
                .store(true),
            FieldDef::many2one("parent_channel_id", "discuss.channel")
                .help("Parent channel")
                .ondelete("cascade")
                .index(true)
                .bypass_search_access(true)
                .readonly(true),
            FieldDef::one2many("sub_channel_ids", "discuss.channel", "parent_channel_id")
                .string("Sub Channels")
                .readonly(true),
            FieldDef::many2one("from_message_id", "mail.message")
                .help("The message the channel was created from.")
                .readonly(true),
            FieldDef::char("sfu_channel_uuid").groups("base.group_system"),
            FieldDef::char("sfu_server_url").groups("base.group_system"),
            FieldDef::one2many("rtc_session_ids", "discuss.channel.rtc.session", "channel_id")
                .groups("base.group_system"),
            FieldDef::one2many("call_history_ids", "discuss.call.history", "channel_id"),
            FieldDef::boolean("is_member")
                .string("Is Member")
                .compute("_compute_is_member")
                .search("_search_is_member")
                .compute_sudo(true),
            // sudo: discuss.channel - sudo for performance, self member can be
            // accessed on accessible channel (discuss_channel.py:139)
            FieldDef::many2one("self_member_id", "discuss.channel.member")
                .compute("_compute_self_member_id")
                .search("_search_self_member_id")
                .compute_sudo(true),
            FieldDef::boolean("can_self_edit_readonly_channel")
                .compute("_compute_can_self_edit_readonly_channel"),
            // sudo: discuss.channel - sudo for performance, invited members can
            // be accessed on accessible channel (discuss_channel.py:142); a
            // computed one2many, like the Python (no inverse field).
            FieldDef::one2many("invited_member_ids", "discuss.channel.member", "")
                .compute("_compute_invited_member_ids")
                .compute_sudo(true),
            FieldDef::datetime("meeting_start_dt").string("Meeting Start").compute("_compute_meeting_dt"),
            FieldDef::datetime("meeting_stop_dt").string("Meeting End").compute("_compute_meeting_dt"),
            FieldDef::integer("member_count")
                .string("Member Count")
                .compute("_compute_member_count")
                .compute_sudo(true),
            FieldDef::integer("message_count")
                .string("# Messages")
                .readonly(true)
                .compute("_compute_message_count"),
            FieldDef::datetime("last_interest_dt")
                .string("Last Activity")
                .default(last_interest_dt_default())
                .index(true)
                .help("Contains the date and time of the last interesting event that happened in this channel. This updates itself when new message posted."),
            FieldDef::many2many("group_ids", "res.groups", "", "", "")
                .string("Auto Subscription")
                .help("Members of those groups will automatically added as followers. Note that they will be able to manage their subscription manually if necessary."),
            // access (discuss_channel.py:159-167); `default=_generate_random_token`
            // resolves through the registry (the method is registered by the
            // discuss_channel_2 unit).
            FieldDef::char("uuid").string("UUID").size(50).default("_generate_random_token").copy(false),
            FieldDef::many2one("group_public_id", "res.groups")
                .string("Authorized Group")
                .compute("_compute_group_public_id")
                .recursive(true)
                .readonly(false)
                .store(true),
            FieldDef::char("invitation_url").string("Invitation URL").compute("_compute_invitation_url"),
            FieldDef::one2many("channel_name_member_ids", "discuss.channel.member", "")
                .compute("_compute_channel_name_member_ids")
                .help("Members from which the channel name is computed when the name field is empty."),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        // every `def` of the Python class lies after line 95: the methods are
        // registered by the later units (`discuss_channel_2.rs`, `..._3.rs`);
        // `_generate_random_token` (discuss_channel.py:96) belongs to them too.
        Vec::new()
    }
}

/// `default=lambda self: fields.Datetime.now() - timedelta(seconds=1)`
/// (discuss_channel.py:150): one second in the past, so that a channel created
/// now sorts after channels with a message.
fn last_interest_dt_default() -> odoo_orm::fields::DefaultFn {
    Arc::new(|_recs: &Records| {
        Box::pin(async move {
            let now = odoo_orm::fields_temporal::datetime_now();
            Ok::<Value, OdooError>(Value::Datetime(now - chrono::Duration::seconds(1)))
        })
    })
}

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(DiscussChannel)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_avatar_initials() {
        // "John Doe" becomes "JD"
        assert_eq!(avatar_initials("John Doe"), "JD");
        // a single word yields a single letter
        assert_eq!(avatar_initials("Jane"), "J");
        // empty / no name
        assert_eq!(avatar_initials(""), "");
        // the Python `(name or "").split()` splits on any whitespace
        assert_eq!(avatar_initials("foo   bar"), "FB");
        assert_eq!(avatar_initials("   "), "");
    }

    #[test]
    fn test_module_constants() {
        // the group avatar keeps its placeholder color (the replace target of
        // `_generate_avatar`, discuss_channel.py:355)
        assert!(GROUP_AVATAR.contains(r##"fill="#875a7b""##));
        assert!(GROUP_AVATAR.starts_with("<svg"));
    }

    #[test]
    fn test_meta_describes_the_python_class() {
        let channel = DiscussChannel;
        assert_eq!(channel.module(), "mail");
        let meta = channel.meta();
        // _name / _description / _inherit
        assert_eq!(meta.name.as_deref(), Some("discuss.channel"));
        assert_eq!(meta.description.as_deref(), Some("Discussion Channel"));
        assert!(!meta.abstract_);
        assert!(!meta.transient);
        assert_eq!(
            meta.inherit,
            vec!["mail.thread".to_string(), "bus.sync.mixin".to_string()]
        );
        // the class attributes kept as associated constants
        assert_eq!(DiscussChannel::MAIL_FLAT_THREAD, false);
        assert_eq!(DiscussChannel::MAIL_POST_ACCESS, "read");
        assert_eq!(DiscussChannel::MAIL_MESSAGE_REACTION_ACCESS, "read");
        assert_eq!(DiscussChannel::MAX_BOUNCE_LIMIT, 10);
        // the SQL constraints and the unique index, in the Python order
        let names: Vec<&str> = meta.sql_constraints.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "from_message_id_unique",
                "member_indices_channel_check",
                "member_indices_chat_check",
                "uuid_unique",
                "group_public_id_check",
                "readonly_channel_type_check",
            ]
        );
        assert_eq!(meta.sql_constraints[0].definition, "UNIQUE(from_message_id)");
        assert_eq!(
            meta.sql_constraints[0].message,
            "Messages can only be linked to one sub-channel"
        );
        assert_eq!(meta.indexes.len(), 1);
        assert_eq!(meta.indexes[0].name, "member_indices_unique");
        // `get_definition` prefixes the SQL kind (Python's `Index.__repr__`)
        assert_eq!(
            meta.indexes[0].get_definition(),
            "UNIQUE INDEX (member_indices) WHERE channel_type = 'chat'"
        );
        assert_eq!(meta.indexes[0].message, "A chat should have unique member combination.");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = DiscussChannel.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "active",
                "can_join",
                "can_leave",
                "channel_type",
                "is_editable",
                "is_readonly",
                "default_display_mode",
                "description",
                "image_128",
                "avatar_128",
                "avatar_cache_key",
                "discuss_category_id",
                "channel_partner_ids",
                "channel_member_ids",
                "member_indices",
                "parent_channel_id",
                "sub_channel_ids",
                "from_message_id",
                "sfu_channel_uuid",
                "sfu_server_url",
                "rtc_session_ids",
                "call_history_ids",
                "is_member",
                "self_member_id",
                "can_self_edit_readonly_channel",
                "invited_member_ids",
                "meeting_start_dt",
                "meeting_stop_dt",
                "member_count",
                "message_count",
                "last_interest_dt",
                "group_ids",
                "uuid",
                "group_public_id",
                "invitation_url",
                "channel_name_member_ids",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // name: Char('Name', required=True)
        let name = field("name");
        assert_eq!(name.string.as_deref(), Some("Name"));
        assert_eq!(name.required, Some(true));
        // active: Boolean(default=True, help=...) — no string: the setup
        // capitalizes the field name like Python
        let active = field("active");
        assert_eq!(active.string, None);
        let Some(odoo_orm::fields::MethodSpec::Static(active_default)) = &active.default else {
            panic!("active carries a static default");
        };
        assert_eq!(active_default, &v!(true));
        // channel_type: the selection values, default / required / readonly
        let channel_type = field("channel_type");
        assert_eq!(channel_type.string.as_deref(), Some("Conversation Type"));
        assert_eq!(channel_type.required, Some(true));
        assert_eq!(channel_type.readonly, Some(true));
        let Some(odoo_orm::fields::MethodSpec::Static(type_default)) = &channel_type.default else {
            panic!("channel_type carries a static default");
        };
        assert_eq!(type_default, &v!("channel"));
        let odoo_orm::fields::FieldArgs::Selection {
            selection: Some(odoo_orm::fields::SelectionSpec::Static(selection)),
            ..
        } = &channel_type.args
        else {
            panic!("channel_type carries a static selection");
        };
        assert_eq!(
            selection,
            &vec![
                ("chat".to_string(), "Chat".to_string()),
                ("channel".to_string(), "Channel".to_string()),
                ("group".to_string(), "Group Chat".to_string()),
            ]
        );
        // image_128 / avatar_128: Image with max_width / max_height
        for (name_, computed) in [("image_128", false), ("avatar_128", true)] {
            let image = field(name_);
            let odoo_orm::fields::FieldArgs::Image { max_width, max_height, .. } = &image.args
            else {
                panic!("{name_} is an image");
            };
            assert_eq!(*max_width, Some(128), "{name_}");
            assert_eq!(*max_height, Some(128), "{name_}");
            assert_eq!(image.compute.is_some(), computed, "{name_}");
        }
        // channel_partner_ids: computed many2many(res.partner) with inverse
        // and search
        let partner_ids = field("channel_partner_ids");
        assert_eq!(partner_ids.comodel(), Some("res.partner"));
        assert_eq!(
            partner_ids.compute.as_ref().and_then(|c| c.as_name()),
            Some("_compute_channel_partner_ids")
        );
        assert_eq!(
            partner_ids.inverse.as_ref().and_then(|i| i.as_name()),
            Some("_inverse_channel_partner_ids")
        );
        assert_eq!(
            partner_ids.search.as_ref().and_then(|s| s.as_name()),
            Some("_search_channel_partner_ids")
        );
        // channel_member_ids: one2many(discuss.channel.member, channel_id)
        let member_ids = field("channel_member_ids");
        assert_eq!(member_ids.comodel(), Some("discuss.channel.member"));
        let odoo_orm::fields::FieldArgs::One2many { inverse_name, .. } = &member_ids.args else {
            panic!("channel_member_ids is a one2many");
        };
        assert_eq!(inverse_name.as_deref(), Some("channel_id"));
        // member_indices: Char(compute, precompute=True, store=True)
        let member_indices = field("member_indices");
        assert_eq!(
            member_indices.compute.as_ref().and_then(|c| c.as_name()),
            Some("_compute_member_indices")
        );
        assert_eq!(member_indices.precompute, Some(true));
        assert_eq!(member_indices.store, Some(true));
        // parent_channel_id: Many2one ondelete=cascade, bypass_search_access
        let parent = field("parent_channel_id");
        let odoo_orm::fields::FieldArgs::Many2one { ondelete, bypass_search_access, .. } = &parent.args
        else {
            panic!("parent_channel_id is a many2one");
        };
        assert_eq!(ondelete.as_deref(), Some("cascade"));
        assert_eq!(*bypass_search_access, Some(true));
        // is_member / self_member_id: compute_sudo=True
        for name_ in ["is_member", "self_member_id", "invited_member_ids", "member_count"] {
            assert_eq!(field(name_).compute_sudo, Some(true), "{name_}");
        }
        // the group-limited fields
        let xml_ids = |f: &FieldDef| match &f.groups {
            Some(odoo_orm::fields::GroupsSpec::XmlIds(xml_ids)) => xml_ids.clone(),
            _ => String::new(),
        };
        assert_eq!(xml_ids(field("sfu_channel_uuid")), "base.group_system");
        assert_eq!(xml_ids(field("sfu_server_url")), "base.group_system");
        assert_eq!(xml_ids(field("rtc_session_ids")), "base.group_system");
        // uuid: Char(size=50, default=_generate_random_token, copy=False)
        let uuid = field("uuid");
        assert_eq!(uuid.string.as_deref(), Some("UUID"));
        let odoo_orm::fields::FieldArgs::Char { size, .. } = &uuid.args else {
            panic!("uuid is a char");
        };
        assert_eq!(*size, Some(50));
        assert_eq!(uuid.default.as_ref().and_then(|d| d.as_name()), Some("_generate_random_token"));
        assert_eq!(uuid.copy, Some(false));
        // group_public_id: computed stored many2one, recursive, writable
        let group_public_id = field("group_public_id");
        assert_eq!(group_public_id.comodel(), Some("res.groups"));
        assert_eq!(group_public_id.recursive, Some(true));
        assert_eq!(group_public_id.readonly, Some(false));
        assert_eq!(group_public_id.store, Some(true));
        // invited_member_ids / channel_name_member_ids: computed one2many with
        // no inverse field (the port keeps an empty inverse name)
        for name_ in ["invited_member_ids", "channel_name_member_ids"] {
            let one2many = field(name_);
            let odoo_orm::fields::FieldArgs::One2many { inverse_name, .. } = &one2many.args else {
                panic!("{name_} is a one2many");
            };
            assert_eq!(inverse_name.as_deref(), Some(""), "{name_}");
        }
        // last_interest_dt: Datetime indexed with the one-second-in-the-past
        // default
        let last_interest_dt = field("last_interest_dt");
        assert_eq!(last_interest_dt.index, Some(odoo_orm::fields::IndexSpec::BTree));
    }

    #[tokio::test]
    async fn test_channel_predicates() {
        let mut registry = odoo_orm::registry::Registry::init("test_db", Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new(
            "discuss.channel",
            odoo_orm::model_class::ModelMeta::new("discuss.channel"),
        );
        class.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
        class
            .fields
            .insert("channel_type".to_string(), odoo_orm::fields::FieldDef::char("channel_type"));
        class.fields.insert(
            "default_display_mode".to_string(),
            odoo_orm::fields::FieldDef::char("default_display_mode"),
        );
        class.fields.insert(
            "parent_channel_id".to_string(),
            odoo_orm::fields::FieldDef::many2one("parent_channel_id", "discuss.channel"),
        );
        registry.models.insert("discuss.channel".to_string(), Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = env.model("discuss.channel").browse(vec![odoo_orm::identifiers::Id::Db(1)]);
        // a channel (the fields are seeded: the null cursor has no row for the
        // record, so an unseeded field read would leave the cache)
        recs.update_cache(
            vals! {
                "channel_type": "channel",
                "default_display_mode": null,
                "parent_channel_id": null,
            },
            false,
        )
        .await
        .unwrap();
        assert!(is_channel(&recs).await.unwrap());
        assert!(is_channel_or_group(&recs).await.unwrap());
        assert!(!is_videocall(&recs).await.unwrap());
        assert!(!is_meeting(&recs).await.unwrap());
        // a full-screen-video group is a meeting, not a channel
        recs.update_cache(
            vals! {
                "channel_type": "group",
                "default_display_mode": "video_full_screen",
                "parent_channel_id": null,
            },
            false,
        )
        .await
        .unwrap();
        assert!(!is_channel(&recs).await.unwrap());
        assert!(is_channel_or_group(&recs).await.unwrap());
        assert!(is_videocall(&recs).await.unwrap());
        assert!(is_meeting(&recs).await.unwrap());
        // a chat is neither
        recs.update_cache(
            vals! {"channel_type": "chat", "default_display_mode": null, "parent_channel_id": null},
            false,
        )
        .await
        .unwrap();
        assert!(!is_channel(&recs).await.unwrap());
        assert!(!is_channel_or_group(&recs).await.unwrap());
        assert!(!is_meeting(&recs).await.unwrap());
    }

    #[test]
    fn test_defs_lists_discuss_channel() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].meta().name.as_deref(), Some("discuss.channel"));
        // the class head registers no method (they live in the later units of
        // the file)
        assert!(DiscussChannel.methods().is_empty());
    }
}
