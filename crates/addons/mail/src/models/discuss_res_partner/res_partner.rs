//! Port of `odoo/addons/mail/models/discuss/res_partner.py` (unit
//! mail-mdl-discuss_res_partner): the discuss extension of `res.partner` —
//! the channel fields, the in-call flag and the channel-invite / mention
//! suggestion searches.
//!
//! `mail.tools.discuss.Store` (`mail/tools/discuss.py`, mail tools unit) has
//! no Rust type yet: every `Store` construction and `store.add` call below is
//! a `todo!()` seam, the rest of each method body is ported in the Python
//! order.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::table_objects::TableObject;
use odoo_tools::mail::{email_normalize, single_email_re_is_match};

use super::{domain_value, id_or_null, ids_of_value, ids_value_list, rec_ids_value, ret_records, ret_value};

/// `class ResPartner(models.Model)` (res_partner.py:10):
/// `_inherit = "res.partner"` — the discuss channels of a partner, its
/// one2many channel memberships, its in-call flag and its rtc sessions.
pub struct ResPartner;

impl ModelDef for ResPartner {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.partner"]) // _inherit, no _name
            // `_internal_active_idx = models.Index("(active) WHERE partner_share IS NOT TRUE")`
            .index(TableObject::index(
                "_internal_active_idx",
                "(active) WHERE partner_share IS NOT TRUE",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2many("channel_ids", "discuss.channel", "discuss_channel_member", "partner_id", "channel_id")
                .string("Channels")
                .copy(false),
            FieldDef::one2many("channel_member_ids", "discuss.channel.member", "partner_id"),
            FieldDef::boolean("is_in_call").compute("_compute_is_in_call").groups("base.group_system"),
            FieldDef::one2many("rtc_session_ids", "discuss.channel.rtc.session", "partner_id"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends("rtc_session_ids")
            Method::new("_compute_is_in_call", _compute_is_in_call).depends(&["rtc_session_ids"]),
            // @api.depends("name", "email")
            // @api.depends_context("display_email", "formatted_display_name")
            Method::new("_compute_display_name", _compute_display_name)
                .depends(&["name", "email"])
                .depends_context(&["display_email", "formatted_display_name"]),
            // @api.readonly
            // @api.model
            Method::new("search_for_channel_invite", search_for_channel_invite).model().readonly(),
            // @api.model
            Method::new("_get_channel_invite_domain", _get_channel_invite_domain).model(),
            // @api.readonly
            // @api.model
            Method::new("_search_for_channel_invite", _search_for_channel_invite).model().readonly(),
            Method::new("_store_channel_invite_fields", _store_channel_invite_fields),
            // @api.readonly
            // @api.model
            Method::new("get_mention_suggestions_from_channel", get_mention_suggestions_from_channel)
                .model()
                .readonly(),
        ]
    }
}

method! {
    /// `_compute_is_in_call(self)` (res_partner.py:28),
    /// `@api.depends("rtc_session_ids")`.
    pub async fn _compute_is_in_call(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            // Python: `partner.is_in_call = bool(partner.rtc_session_ids)`
            let is_in_call = !partner.recs("rtc_session_ids").await?.is_empty();
            partner.set("is_in_call", Value::from(is_in_call)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name(self)` (res_partner.py:34),
    /// `@api.depends("name", "email")`
    /// `@api.depends_context("display_email", "formatted_display_name")`:
    /// without the `display_email` context flag the base compute runs;
    /// otherwise the name carries the email, in double-dashes when the
    /// `formatted_display_name` flag is set.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if not self.env.context.get("display_email"):`
        if !recs.env().context().get("display_email").is_some_and(Value::is_truthy) {
            return cx.call_super(recs, args, kwargs).await;
        }
        for partner in recs.iter() {
            let name = partner.get("name").await?;
            let email = partner.get("email").await?;
            // Python: `partner.display_name = f"{partner.name}" +
            //          (f" --({partner.email})--" if partner.email else "")`
            // when `self.env.context.get("formatted_display_name")`, else
            // `f"{partner.name}" + (f" ({partner.email})" if partner.email else "")`
            let formatted = recs.env().context().get("formatted_display_name").is_some_and(Value::is_truthy);
            let mut display_name = name.to_string();
            if email.is_truthy() {
                if formatted {
                    display_name += &format!(" --({})--", email.to_string());
                } else {
                    display_name += &format!(" ({})", email.to_string());
                }
            }
            partner.set("display_name", display_name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `search_for_channel_invite(self, search_term, channel_id=None,
    /// limit=30, with_portal_users=False)` (res_partner.py:46),
    /// `@api.readonly` `@api.model`: returns partners matching search_term
    /// that can be invited to a channel.
    ///
    /// - If `channel_id` is specified, only partners that can actually be
    ///   invited to the channel are returned (not already members, and in
    ///   accordance to the channel configuration).
    /// - If no matching partners are found and the search term is a valid
    ///   email address, then the method may return `selectable_email` as a
    ///   fallback direct email invite, provided that the channel allows
    ///   invites by email.
    ///
    /// :param with_portal_users: whether portal users may be included in the
    ///     results. Should only be set when the channel configuration
    ///     actually allows portal users to be invited (e.g. a "group"
    ///     channel), as including them is significantly more expensive.
    ///
    /// TODO(port): the result dict carries `store_data`, a
    /// `mail.tools.discuss.Store` (mail tools unit); the search and the email
    /// fallback below are ported, the result assembly panics at the seam.
    pub async fn search_for_channel_invite(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let search_term: String = p.get("search_term", String::new())?;
        let channel_id: Value = p.get("channel_id", Value::Null)?;
        let limit: i64 = p.get("limit", 30)?;
        let with_portal_users: bool = p.get("with_portal_users", false)?;
        p.done()?;
        // Python: `store = Store()` (res_partner.py:60) — the discuss Store
        // tool is not ported; the port carries a null placeholder and the
        // Store seams of this method and of `_search_for_channel_invite`
        // panic (see the status file).
        let store = Value::Null;
        // Python: `partner_ids = self._search_for_channel_invite(store,
        //          search_term, channel_id, limit, with_portal_users)`
        let partner_ids = ret_value(
            recs.call(
                "_search_for_channel_invite",
                &[
                    store,
                    Value::from(search_term.clone()),
                    channel_id.clone(),
                    Value::from(limit),
                    Value::from(with_portal_users),
                ],
                &Object::new(),
            )
            .await?,
            "res.partner._search_for_channel_invite",
        )?;
        let mut selectable_email = Value::Null; // Python: None
        let mut email_already_sent = Value::Null; // Python: None
        // Python: `if not partner_ids and single_email_re.match(search_term):`
        if partner_ids.as_slice().map_or(true, |ids| ids.is_empty()) && single_email_re_is_match(&search_term) {
            // Python: `email = email_normalize(search_term)` — `None` when
            // the email does not normalize (a falsy email in the domains)
            let email = Value::from(email_normalize(&search_term, true));
            // Python: `channel = self.env["discuss.channel"].search_fetch([("id", "=", int(channel_id))])`
            // — `int(None)` is the TypeError-like internal error
            let channel_id_int = channel_id.to_i64().ok_or_else(|| {
                OdooError::internal("int() argument must be a string or a real number, not 'NoneType'")
            })?;
            let channel = recs
                .model("discuss.channel")
                .search_fetch(&v!([v!(["id", "=", channel_id_int])]), None, 0, None, None)
                .await?;
            let channel_id_value = id_or_null(&channel)?;
            // Python: `member_domain = Domain("channel_id", "=", channel.id)
            //          & Domain("invitation_sent_dt", "=", False)`
            let member_domain = Domain::condition("channel_id", "=", channel_id_value.clone())
                .and_(Domain::condition("invitation_sent_dt", "=", Value::Bool(false)));
            // Python: `member_domain &= Domain("guest_id.email", "=", email)
            //          | Domain("partner_id.email", "=", email)`
            let member_domain = member_domain.and_(
                Domain::condition("guest_id.email", "=", email.clone())
                    .or_(Domain::condition("partner_id.email", "=", email.clone())),
            );
            // Python: `if channel._allow_invite_by_email() and not
            //          self.env["discuss.channel.member"].search_count(member_domain):`
            let allow_invite_by_email = ret_value(
                channel.call("_allow_invite_by_email", &[], &Object::new()).await?,
                "discuss.channel._allow_invite_by_email",
            )?
            .is_truthy();
            let member_count = recs
                .model("discuss.channel.member")
                .search_count(&domain_value(&member_domain), None)
                .await?;
            if allow_invite_by_email && member_count == 0 {
                selectable_email = email.clone();
                // sudo - mail.mail: checking mail records to determine if an email was already sent is acceptable.
                // Python: `email_already_sent = self.env["mail.mail"].sudo().search_count([
                //     ("email_to", "=", email), ("model", "=", "discuss.channel"),
                //     ("res_id", "=", channel.id)]) > 0`
                email_already_sent = Value::from(
                    recs.model("mail.mail")
                        .sudo(true)
                        .search_count(
                            &v!([
                                v!(["email_to", "=", email.clone()]),
                                v!(["model", "=", "discuss.channel"]),
                                v!(["res_id", "=", channel_id_value]),
                            ]),
                            None,
                        )
                        .await?
                        > 0,
                );
            }
        }
        // Python: `return {"email_already_sent": email_already_sent,
        //          "partner_ids": partner_ids, "selectable_email":
        //          selectable_email, "store_data": store}` — the `store_data`
        // entry needs the discuss Store tool.
        let _ = (partner_ids, selectable_email, email_already_sent);
        todo!("TODO(port): res_partner.py:97 uses mail.tools.discuss.Store (mail tools unit)")
    }
}

method! {
    /// `_get_channel_invite_domain(self, channel, with_portal_users=False)`
    /// (res_partner.py:105), `@api.model`: returns the domain of the partners
    /// that may be invited to ``channel``.
    ///
    /// Shared by the Discuss invitation panel and the back-end channel form,
    /// so that both propose the same candidates.
    ///
    /// :param channel: channel to invite to, empty recordset to only apply
    ///     the channel independent conditions (discuss.channel recordset;
    ///     travels through the dynamic call as its ids, contract §13).
    /// :param with_portal_users: whether portal users may be included in the
    ///     results.
    ///
    /// The returned domain travels in its legacy list form (`Domain`.
    /// `iter_legacy()`).
    pub async fn _get_channel_invite_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let channel_value: Value = p.get("channel", Value::Null)?;
        let with_portal_users: bool = p.get("with_portal_users", false)?;
        p.done()?;
        // Python: `channel` — the empty recordset when the call carried no id
        let channel = recs.model("discuss.channel").browse(ids_of_value(&channel_value));
        // Python: `domain = Domain.AND([
        //     [("active", "=", True)],
        //     [("user_ids", "!=", False)],
        //     [("user_ids.active", "=", True)]])`
        let mut domain = Domain::and_all(vec![
            Domain::condition("active", "=", Value::Bool(true)),
            Domain::condition("user_ids", "!=", Value::Bool(false)),
            Domain::condition("user_ids.active", "=", Value::Bool(true)),
        ]);
        if !with_portal_users {
            // Same as "user_ids.share = False" but the planner starts from res_partner_internal_active_idx
            // instead of walking the partners by name.
            // Python: `domain &= Domain("partner_share", "=", False)`
            domain = domain.and_(Domain::condition("partner_share", "=", Value::Bool(false)));
        }
        // Python: `if channel:`
        if !channel.is_empty() {
            // Python: `domain &= Domain("channel_ids", "not in", channel.id)`
            domain = domain.and_(Domain::condition("channel_ids", "not in", id_or_null(&channel)?));
            // Python: `if channel.group_public_id:`
            let group_public_id = channel.recs("group_public_id").await?;
            if !group_public_id.is_empty() {
                // Python: `domain &= Domain("user_ids.all_group_ids", "in", channel.group_public_id.id)`
                domain = domain.and_(Domain::condition("user_ids.all_group_ids", "in", id_or_null(&group_public_id)?));
            }
        }
        Ok(Ret::Value(domain_value(&domain)))
    }
}

method! {
    /// `_search_for_channel_invite(self, store, search_term, channel_id=None,
    /// limit=30, with_portal_users=False)` (res_partner.py:135),
    /// `@api.readonly` `@api.model`: search the invitable partners and add
    /// them to the discuss ``store``.
    ///
    /// The ``store`` parameter is a `mail.tools.discuss.Store` in Python, not
    /// ported yet (mail tools unit): it travels as an opaque `Value` and the
    /// `store.add` below stops the method before it can return the partner
    /// ids.
    pub async fn _search_for_channel_invite(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _store: Value = p.get("store", Value::Null)?;
        let search_term: String = p.get("search_term", String::new())?;
        let channel_id: Value = p.get("channel_id", Value::Null)?;
        let limit: i64 = p.get("limit", 30)?;
        let with_portal_users: bool = p.get("with_portal_users", false)?;
        p.done()?;
        // Python: `channel = self.env["discuss.channel"]`
        let mut channel = recs.model("discuss.channel");
        // Python: `if channel_id:`
        if channel_id.is_truthy() {
            // Python: `channel = self.env["discuss.channel"].search([("id", "=", int(channel_id))])`
            let channel_id_int = channel_id.to_i64().ok_or_else(|| {
                OdooError::internal("int() argument must be a string or a real number, not 'NoneType'")
            })?;
            channel = recs
                .model("discuss.channel")
                .search(&v!([v!(["id", "=", channel_id_int])]), 0, None, None)
                .await?;
        }
        // Python: `domain = self._get_channel_invite_domain(channel,
        //          with_portal_users) & Domain.AND([
        //     Domain("name", "ilike", search_term) | Domain("email", "ilike", search_term),
        //     [('id', '!=', self.env.user.partner_id.id)]])`
        let invite_domain = ret_value(
            recs.call(
                "_get_channel_invite_domain",
                &[rec_ids_value(&channel)?, Value::from(with_portal_users)],
                &Object::new(),
            )
            .await?,
            "res.partner._get_channel_invite_domain",
        )?;
        let user_partner_id = recs.env().user().recs("partner_id").await?;
        let mut domain = Domain::new(&invite_domain)?
            .and_(
                Domain::condition("name", "ilike", Value::from(search_term.clone()))
                    .or_(Domain::condition("email", "ilike", Value::from(search_term))),
            )
            .and_(Domain::condition("id", "!=", id_or_null(&user_partner_id)?));
        // Python: `if not with_portal_users:`
        if !with_portal_users {
            // The planner otherwise walks every partner by name when the term is short or empty.
            // sudo: res.users - can read the internal users to start the search from their partners
            // Python: `internal_partners = self.env["res.users"].sudo().search_fetch(
            //     [("share", "=", False)], ["partner_id"])`
            let internal_partners = recs
                .model("res.users")
                .sudo(true)
                .search_fetch(&v!([v!(["share", "=", false])]), Some(&["partner_id"]), 0, None, None)
                .await?;
            // Python: `domain &= Domain("id", "in", internal_partners.partner_id.ids)`
            let partner_ids = internal_partners.recs("partner_id").await?.int_ids()?;
            domain = domain.and_(Domain::condition("id", "in", Value::from_vec(partner_ids)));
        }
        // Python: `selectable_partners = self.search(domain, limit=limit + 1, order="name, id")`
        let selectable_partners = recs
            .search(&domain_value(&domain), 0, Some(limit + 1), Some("name, id"))
            .await?;
        // Python: `store.add(selectable_partners, "_store_channel_invite_fields",
        //          fields_params={"channel": channel})` then
        //          `return selectable_partners.ids` — the Store tool is not
        // ported, so the method stops here instead of returning the ids.
        let _ = &selectable_partners;
        todo!("TODO(port): res_partner.py:158 uses mail.tools.discuss.Store.add (mail tools unit)")
    }
}

method! {
    /// `_store_channel_invite_fields(self, res, *, channel)` (res_partner.py:165):
    /// the fields the discuss `Store` reads on an invitable partner — the
    /// plain partner fields.
    ///
    /// TODO(port): the body needs `mail.tools.discuss.Store.FieldList`, not
    /// ported yet (mail tools unit); the `res` parameter carries it as a
    /// plain `Value` until then.
    pub async fn _store_channel_invite_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        let _channel: Value = p.get("channel", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_partner.py:165 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `get_mention_suggestions_from_channel(self, channel_id, search,
    /// limit=8)` (res_partner.py:170), `@api.readonly` `@api.model`: return
    /// 'limit'-first partners' such that the name or email matches a
    /// 'search' string. Prioritize partners that are also (internal) users,
    /// and then extend the research to all partners. Only members of the
    /// given channel are returned.
    ///
    /// TODO(port): the result is a `mail.tools.discuss.Store` (mail tools
    /// unit); the searches below are ported in the Python order and the
    /// result assembly panics at the Store seam.
    pub async fn get_mention_suggestions_from_channel(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let channel_id: Value = p.get("channel_id", Value::Null)?;
        let search: String = p.get("search", String::new())?;
        let limit: i64 = p.get("limit", 8)?;
        p.done()?;
        // Python: `channel = self.env["discuss.channel"].search([("id", "=", channel_id)])`
        let channel = recs
            .model("discuss.channel")
            .search(&v!([v!(["id", "=", channel_id])]), 0, None, None)
            .await?;
        // Python: `if not channel: return []`
        if channel.is_empty() {
            return Ok(Ret::Value(v!([])));
        }
        // Python: `channel.parent_channel_id | channel`
        let parent_channel = channel.recs("parent_channel_id").await?;
        let channel_with_parent = parent_channel.union_one(&channel)?;
        // Python: `(channel.parent_channel_id or channel)`
        let main_channel = if parent_channel.is_empty() {
            channel.clone()
        } else {
            parent_channel
        };
        // Python: `domain = Domain([self._get_mention_suggestions_domain(search),
        //          ("channel_ids", "in", (channel.parent_channel_id | channel).ids)])`
        let mention_domain = ret_value(
            recs.call("_get_mention_suggestions_domain", &[Value::from(search.clone())], &Object::new())
                .await?,
            "res.partner._get_mention_suggestions_domain",
        )?;
        let domain = Domain::new(&mention_domain)?.and_(Domain::condition(
            "channel_ids",
            "in",
            Value::from_vec(ids_value_list(&channel_with_parent)?),
        ));
        // Python: `extra_domain = Domain([('user_ids', '!=', False),
        //          ('user_ids.active', '=', True), ('partner_share', '=', False)])`
        let mut extra_domain = Domain::condition("user_ids", "!=", Value::Bool(false))
            .and_(Domain::condition("user_ids.active", "=", Value::Bool(true)))
            .and_(Domain::condition("partner_share", "=", Value::Bool(false)));
        // Python: `allowed_group = (channel.parent_channel_id or channel).group_public_id`
        let allowed_group = main_channel.recs("group_public_id").await?;
        if !allowed_group.is_empty() {
            // Python: `extra_domain &= Domain("user_ids.all_group_ids", "in", allowed_group.id)`
            extra_domain = extra_domain.and_(Domain::condition(
                "user_ids.all_group_ids",
                "in",
                id_or_null(&allowed_group)?,
            ));
        }
        // Python: `partners = self._search_mention_suggestions(domain, limit, extra_domain)`
        let partners = ret_records(
            recs.call(
                "_search_mention_suggestions",
                &[
                    domain_value(&domain),
                    Value::from(limit),
                    domain_value(&extra_domain),
                ],
                &Object::new(),
            )
            .await?,
            recs,
            "res.partner._search_mention_suggestions",
        )?;
        // Python: `members_domain = [("channel_id", "in",
        //          (channel.parent_channel_id | channel).ids), ("partner_id", "in", partners.ids)]`
        let channel_ids_value = Value::from_vec(ids_value_list(&channel_with_parent)?);
        let partner_ids_value = Value::from_vec(ids_value_list(&partners)?);
        let members_domain = v!([
            v!(["channel_id", "in", channel_ids_value]),
            v!(["partner_id", "in", partner_ids_value]),
        ]);
        // Python: `members = self.env["discuss.channel.member"].search(members_domain)`
        let members = recs.model("discuss.channel.member").search(&members_domain, 0, None, None).await?;
        // Python: `store = Store()` (res_partner.py:196) and the `store.add`
        // calls of the members, the partners, the channel and the per-partner
        // group ids — the discuss Store tool is not ported. The roles search
        // below runs before the (panicking) Store seam, it has no side effect
        // (see the status file).
        match recs
            .model("res.role")
            .search(&v!([v!(["name", "ilike", search])]), 0, Some(8), None)
            .await
        {
            Ok(_roles) => {
                // Python: `store.add(roles, ["name", "user_ids_count"])`
            }
            // Python: `except AccessError: pass`
            Err(err) if matches!(err, OdooError::AccessError(_) | OdooError::AccessDenied(_)) => {}
            Err(err) => return Err(err),
        }
        let _ = (members, partners, allowed_group);
        todo!("TODO(port): res_partner.py:196 uses mail.tools.discuss.Store (mail tools unit)")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::db_id;
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldArgs;
    use odoo_orm::identifiers::{Id, NewId};
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = ResPartner;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // `_inherit = "res.partner"` without `_name`: a pure extension
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.partner".to_string()]);
        // `_internal_active_idx = models.Index("(active) WHERE partner_share IS NOT TRUE")`
        assert_eq!(meta.indexes.len(), 1);
        assert_eq!(meta.indexes[0].name, "_internal_active_idx");
        assert_eq!(meta.indexes[0].get_definition(), "INDEX (active) WHERE partner_share IS NOT TRUE");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = ResPartner.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["channel_ids", "channel_member_ids", "is_in_call", "rtc_session_ids"]);
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // channel_ids: Many2many("discuss.channel", "discuss_channel_member", "partner_id",
        //                        "channel_id", string="Channels", copy=False)
        let channel_ids = field("channel_ids");
        assert_eq!(channel_ids.comodel(), Some("discuss.channel"));
        assert_eq!(channel_ids.string.as_deref(), Some("Channels"));
        assert_eq!(channel_ids.copy, Some(false));
        let FieldArgs::Many2many { relation, column1, column2, .. } = &channel_ids.args else {
            panic!("channel_ids is a many2many");
        };
        assert_eq!(relation.as_deref(), Some("discuss_channel_member"));
        assert_eq!(column1.as_deref(), Some("partner_id"));
        assert_eq!(column2.as_deref(), Some("channel_id"));
        // channel_member_ids: One2many("discuss.channel.member", "partner_id")
        let channel_member_ids = field("channel_member_ids");
        assert_eq!(channel_member_ids.comodel(), Some("discuss.channel.member"));
        let FieldArgs::One2many { inverse_name, .. } = &channel_member_ids.args else {
            panic!("channel_member_ids is a one2many");
        };
        assert_eq!(inverse_name.as_deref(), Some("partner_id"));
        // is_in_call: Boolean(compute="_compute_is_in_call", groups="base.group_system")
        let is_in_call = field("is_in_call");
        assert_eq!(is_in_call.ty, odoo_orm::fields::FieldType::Boolean);
        assert_eq!(is_in_call.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_is_in_call"));
        assert_eq!(
            is_in_call.groups.as_ref().map(|g| match g {
                odoo_orm::fields::GroupsSpec::XmlIds(xmlids) => xmlids.to_string(),
                _ => String::new(),
            }),
            Some("base.group_system".to_string())
        );
        // rtc_session_ids: One2many("discuss.channel.rtc.session", "partner_id")
        let rtc_session_ids = field("rtc_session_ids");
        assert_eq!(rtc_session_ids.comodel(), Some("discuss.channel.rtc.session"));
        let FieldArgs::One2many { inverse_name, .. } = &rtc_session_ids.args else {
            panic!("rtc_session_ids is a one2many");
        };
        assert_eq!(inverse_name.as_deref(), Some("partner_id"));
        // the index flag the Python fields carry by default elsewhere
        assert_eq!(field("channel_member_ids").index, None);
        assert_eq!(field("rtc_session_ids").index, None);
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = ResPartner.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_is_in_call",
                "_compute_display_name",
                "search_for_channel_invite",
                "_get_channel_invite_domain",
                "_search_for_channel_invite",
                "_store_channel_invite_fields",
                "get_mention_suggestions_from_channel",
            ]
        );
        let method = |name: &str| methods.iter().find(|m| m.name == name).unwrap();
        // @api.depends("rtc_session_ids")
        assert_eq!(method("_compute_is_in_call").flags.depends, vec!["rtc_session_ids"]);
        // @api.depends("name", "email") @api.depends_context("display_email", "formatted_display_name")
        let display_name = method("_compute_display_name");
        assert_eq!(display_name.flags.depends, vec!["name", "email"]);
        assert_eq!(
            display_name.flags.depends_context,
            vec!["display_email".to_string(), "formatted_display_name".to_string()]
        );
        // @api.readonly @api.model on the three public searches
        for name in ["search_for_channel_invite", "_search_for_channel_invite", "get_mention_suggestions_from_channel"] {
            let flags = &method(name).flags;
            assert!(flags.model, "{name} is @api.model");
            assert!(flags.readonly, "{name} is @api.readonly");
        }
        // @api.model on the domain helper
        assert!(method("_get_channel_invite_domain").flags.model);
    }

    /// An empty `res.partner` recordset over a bare registry (the domain
    /// helper only reads its arguments when the channel is empty).
    fn test_partner_recs() -> Records {
        let mut registry = Registry::init("discuss_res_partner_entry", Vec::new());
        registry.set_model("res.partner", Arc::new(ModelClass::new("res.partner", ResPartner.meta())));
        let mut channel_class = ModelClass::new("discuss.channel", ModelMeta::new("discuss.channel"));
        channel_class.fields.insert(
            "group_public_id".into(),
            {
                let name = "group_public_id".to_string();
                let mut f = FieldDef::many2one("group_public_id", "res.groups");
                f.setup_attrs("discuss.channel", &name);
                f
            },
        );
        registry.set_model("discuss.channel", Arc::new(channel_class));
        Environment::null_cursor(Arc::new(registry)).model("res.partner")
    }

    /// The `MethodFn` of a registered method of `ResPartner`.
    fn partner_fn(name: &str) -> odoo_orm::method::MethodFn {
        ResPartner.methods().into_iter().find(|m| m.name == name).unwrap().func
    }

    #[tokio::test]
    async fn test_get_channel_invite_domain_without_channel() {
        // `_get_channel_invite_domain(False, with_portal_users)` builds the
        // channel-independent domain (res_partner.py:116-126).
        let recs = test_partner_recs();
        let domain_fn = partner_fn("_get_channel_invite_domain");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let ret = domain_fn(
            &recs,
            &[v!(false), v!(true)],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(Arc::clone(&chain), 0),
        )
        .await
        .unwrap();
        let domain = Domain::new(&ret_value(ret, "_get_channel_invite_domain").unwrap()).unwrap();
        // with_portal_users=True: only the three ANDed base conditions, the
        // legacy polish form of Python `Domain.AND([...])`
        assert_eq!(
            domain_value(&domain).py_repr(),
            "['&', '&', ['active', '=', True], ['user_ids', '!=', False], ['user_ids.active', '=', True]]"
        );
    }

    #[tokio::test]
    async fn test_get_channel_invite_domain_excludes_portal() {
        // `with_portal_users=False` adds `('partner_share', '=', False)`
        // (res_partner.py:123-126).
        let recs = test_partner_recs();
        let domain_fn = partner_fn("_get_channel_invite_domain");
        let ret = domain_fn(
            &recs,
            &[v!(false), v!(false)],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(
                Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new())),
                0,
            ),
        )
        .await
        .unwrap();
        let repr = ret_value(ret, "_get_channel_invite_domain").unwrap().py_repr();
        assert!(repr.contains("['partner_share', '=', False]"), "{repr}");
        // the base conditions are all there
        assert!(repr.contains("['active', '=', True]"), "{repr}");
        assert!(repr.contains("['user_ids.active', '=', True]"), "{repr}");
    }

    /// The email fallback condition of `search_for_channel_invite`
    /// (res_partner.py:70): `not partner_ids and single_email_re.match(...)`,
    /// and the normalized email the fallback would suggest.
    #[test]
    fn test_email_fallback_matches_single_emails() {
        // `single_email_re.match(search_term)` anchors at the start
        assert!(single_email_re_is_match("bob@example.com"));
        assert!(single_email_re_is_match("bob.smith+tag@sub.example.co.uk"));
        // not a single email: spaces, several addresses, empty
        assert!(!single_email_re_is_match("bob@example.com, alice@example.com"));
        assert!(!single_email_re_is_match("write to bob@example.com"));
        assert!(!single_email_re_is_match(""));
        // `email_normalize(search_term)` (default strict=True): ascii local
        // parts are lower-cased like the Python tool (mail.py:907)
        assert_eq!(
            email_normalize("Bob@Example.com", true).as_deref(),
            Some("bob@example.com")
        );
        assert_eq!(email_normalize("not an email", true), None);
    }

    /// `db_id` rejects the new ids a dynamic call cannot carry as ints.
    #[test]
    fn test_db_id_rejects_new_ids() {
        assert_eq!(db_id(&Id::Db(42)).unwrap(), 42);
        assert!(db_id(&Id::New(NewId::new())).is_err());
    }
}
