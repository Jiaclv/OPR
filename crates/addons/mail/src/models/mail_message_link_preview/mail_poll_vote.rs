//! Port of `odoo/addons/mail/models/mail_poll_vote.py` (unit
//! mail-mdl-mail_message_link_preview): `MailPollVote` (`mail.poll.vote`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::table_objects::TableObject;

/// `class MailPollVote(models.Model)` (mail_poll_vote.py:9):
/// `_name = 'mail.poll.vote'`.
pub struct MailPollVote;

impl ModelDef for MailPollVote {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // _description, _name
        ModelMeta::new("mail.poll.vote")
            .description("Poll vote")
            // _check_user_or_guest_set = models.Constraint(...)
            .sql_constraint(SqlConstraint::new(
                "_check_user_or_guest_set",
                "CHECK (user_id IS NOT NULL OR guest_id IS NOT NULL)",
                "User or guest must be set.",
            ))
            // _unique_option_id_user_id = models.UniqueIndex("(option_id, user_id)",
            //     "User can only vote once per option.")
            .index(TableObject::unique_index(
                "_unique_option_id_user_id",
                "(option_id, user_id)",
                "User can only vote once per option.",
            ))
            // _unique_option_id_guest_id = models.UniqueIndex("(option_id, guest_id)",
            //     "Guest can only vote once per option.")
            .index(TableObject::unique_index(
                "_unique_option_id_guest_id",
                "(option_id, guest_id)",
                "Guest can only vote once per option.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // guest_id = fields.Many2one("mail.guest", ondelete="cascade")
            FieldDef::many2one("guest_id", "mail.guest").ondelete("cascade"),
            // is_self_vote = fields.Boolean(compute="_compute_is_self_vote",
            //     search="_search_is_self_vote")
            FieldDef::boolean("is_self_vote")
                .compute("_compute_is_self_vote")
                .search("_search_is_self_vote"),
            // option_id = fields.Many2one("mail.poll.option", ondelete="cascade",
            //     required=True, index=True)
            FieldDef::many2one("option_id", "mail.poll.option")
                .ondelete("cascade")
                .required(true)
                .index(true),
            // user_id = fields.Many2one("res.users", ondelete="cascade")
            FieldDef::many2one("user_id", "res.users").ondelete("cascade"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            // @api.constrains("guest_id", "user_id")
            Method::new("_check_allow_multiple_options", _check_allow_multiple_options)
                .constrains(&["guest_id", "user_id"]),
            // @api.depends_context("guest", "uid") + @api.depends("user_id", "guest_id")
            Method::new("_compute_is_self_vote", _compute_is_self_vote)
                .depends_context(&["guest", "uid"])
                .depends(&["user_id", "guest_id"]),
            Method::new("_search_is_self_vote", _search_is_self_vote),
            Method::new("_store_vote_fields", _store_vote_fields),
        ]
    }
}

method! {
    /// `create(self, vals_list)` (mail_poll_vote.py:30), `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // votes = super().create(vals_list)
        let ret = cx.call_super(recs, args, kwargs).await?;
        let votes = super::ret_records(ret, "super().create()")?;
        // if votes_on_closed_poll := votes.filtered(
        //     lambda v: v.option_id.poll_id.end_message_id):
        let votes_on_closed_poll = votes
            .filtered(|vote| {
                Box::pin(async move {
                    Ok(vote
                        .recs("option_id")
                        .await?
                        .recs("poll_id")
                        .await?
                        .get("end_message_id")
                        .await?
                        .is_truthy())
                })
            })
            .await?;
        if !votes_on_closed_poll.is_empty() {
            // raise ValidationError(self.env._('Cannot vote on closed poll: "%s"',
            //     format_list(self.env,
            //     votes_on_closed_poll.option_id.poll_id.mapped("poll_question"))))
            let questions = votes_on_closed_poll
                .mapped_recs("option_id")
                .await?
                .mapped_recs("poll_id")
                .await?
                .mapped("poll_question")
                .await?;
            let polls = super::format_list(&questions)?;
            return Err(OdooError::validation(format!(
                "Cannot vote on closed poll: \"{polls}\""
            )));
        }
        Ok(votes.into())
    }
}

method! {
    /// `_check_allow_multiple_options(self)` (mail_poll_vote.py:44),
    /// `@api.constrains("guest_id", "user_id")`.
    pub async fn _check_allow_multiple_options(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // result = self.env["mail.poll.vote"]._read_group(
        //     [("option_id.poll_id", "in", self.option_id.poll_id.ids),
        //      ("option_id.poll_id.allow_multiple_options", "=", False)],
        //     ["option_id.poll_id", "user_id", "guest_id"],
        //     ["__count"],
        //     [("__count", ">", 1)],
        // )
        let poll_ids = recs
            .mapped_recs("option_id")
            .await?
            .mapped_recs("poll_id")
            .await?
            .int_ids()?;
        let domain = v!([
            v!(["option_id.poll_id", "in", Value::from_vec(poll_ids.into_iter().map(Value::Int))]),
            v!(["option_id.poll_id.allow_multiple_options", "=", false]),
        ]);
        let result = recs
            .model("mail.poll.vote")
            .read_group(
                &domain,
                &["option_id.poll_id".to_string(), "user_id".to_string(), "guest_id".to_string()],
                &["__count".to_string()],
                &[v!([v!(["__count", ">", 1])])],
                0,
                None,
                None,
            )
            .await?;
        // if failing_polls := self.env["mail.poll"].browse([r[0].id for r in result]):
        let failing_poll_ids: Vec<Id> = result
            .iter()
            .filter_map(|row| row.as_slice()?.first()?.as_i64().map(Id::Db))
            .collect();
        let failing_polls = recs.model("mail.poll").browse(failing_poll_ids);
        if !failing_polls.is_empty() {
            // raise ValidationError(
            //     self.env._('Cannot vote on poll "%(polls)s": only one vote is allowed
            //     per user.') % {"polls": format_list(self.env,
            //     failing_polls.mapped("poll_question"))})
            let questions = failing_polls.mapped("poll_question").await?;
            let polls = super::format_list(&questions)?;
            return Err(OdooError::validation(format!(
                "Cannot vote on poll \"{polls}\": only one vote is allowed per user."
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_self_vote(self)` (mail_poll_vote.py:62),
    /// `@api.depends_context("guest", "uid")`, `@api.depends("user_id", "guest_id")`.
    pub async fn _compute_is_self_vote(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // user, guest = self.env["res.users"]._get_current_persona()
        let (user, guest) = super::current_persona(recs).await?;
        // self.is_self_vote = False
        recs.set("is_self_vote", false).await?;
        // for vote in self:
        for vote in recs.iter() {
            // if vote.user_id and user == vote.user_id:
            //     vote.is_self_vote = True
            let vote_user = vote.recs("user_id").await?;
            if !vote_user.is_empty()
                && user.as_ref().is_some_and(|user| super::records_ids_eq(user, &vote_user))
            {
                vote.set("is_self_vote", true).await?;
            }
            // if vote.guest_id and guest == vote.guest_id:
            //     vote.is_self_vote = True
            let vote_guest = vote.recs("guest_id").await?;
            if !vote_guest.is_empty()
                && guest.as_ref().is_some_and(|guest| super::records_ids_eq(guest, &vote_guest))
            {
                vote.set("is_self_vote", true).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_is_self_vote(self, operator, operand)` (mail_poll_vote.py:71):
    /// the domain matching the votes of the current user and guest.
    ///
    /// Python returns `NotImplemented` for any operator other than `in`, which
    /// surfaces as a `TypeError` in the caller; the port raises the
    /// equivalent internal error.
    pub async fn _search_is_self_vote(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _operand: Value = p.get("operand", Value::Null)?;
        p.done()?;
        let _ = recs;
        // if operator != "in":
        //     return NotImplemented
        if operator != "in" {
            return Err(OdooError::internal(format!(
                "_search_is_self_vote: operator {operator:?} is not supported (NotImplemented)"
            )));
        }
        // user, guest = self.env["res.users"]._get_current_persona()
        let (user, guest) = super::current_persona(recs).await?;
        // domain_user = Domain("user_id", "=", user.id) if user else Domain.FALSE
        let domain_user = match user {
            Some(user) => Domain::condition(
                "user_id",
                "=",
                odoo_orm::domains::CondValue::from_value(user.id()?.to_value()),
            ),
            None => Domain::false_(),
        };
        // domain_guest = Domain("guest_id", "=", guest.id) if guest else Domain.FALSE
        let domain_guest = match guest {
            Some(guest) => Domain::condition(
                "guest_id",
                "=",
                odoo_orm::domains::CondValue::from_value(guest.id()?.to_value()),
            ),
            None => Domain::false_(),
        };
        // return domain_user | domain_guest
        let domain = domain_user.or_(domain_guest);
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_store_vote_fields(self, res)` (mail_poll_vote.py:79): the fields the
    /// discuss `Store` reads on a poll vote.
    ///
    /// TODO(port): the body needs `mail.tools.discuss.Store.FieldList`, not
    /// ported yet (mail tools unit); the `res` parameter will then carry the
    /// field list instead of a plain value.
    pub async fn _store_vote_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): mail_poll_vote.py:79 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let def = MailPollVote;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.poll.vote"));
        assert_eq!(meta.description.as_deref(), Some("Poll vote"));
        // the CHECK constraint and the two unique indexes with their messages
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "_check_user_or_guest_set");
        assert_eq!(
            meta.sql_constraints[0].definition,
            "CHECK (user_id IS NOT NULL OR guest_id IS NOT NULL)"
        );
        assert_eq!(meta.indexes.len(), 2);
        assert_eq!(meta.indexes[0].name, "_unique_option_id_user_id");
        assert_eq!(meta.indexes[0].get_definition(), "UNIQUE INDEX (option_id, user_id)");
        assert_eq!(meta.indexes[0].message, "User can only vote once per option.");
        assert_eq!(meta.indexes[1].name, "_unique_option_id_guest_id");
        assert_eq!(meta.indexes[1].get_definition(), "UNIQUE INDEX (option_id, guest_id)");
        assert_eq!(meta.indexes[1].message, "Guest can only vote once per option.");

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["guest_id", "is_self_vote", "option_id", "user_id"]);
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // is_self_vote: Boolean(compute=..., search=...)
        let is_self_vote = field("is_self_vote");
        assert_eq!(is_self_vote.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_is_self_vote"));
        assert_eq!(is_self_vote.search.as_ref().and_then(|s| s.as_name()), Some("_search_is_self_vote"));
        // option_id: Many2one("mail.poll.option", ondelete="cascade", required=True, index=True)
        let option_id = field("option_id");
        assert_eq!(option_id.comodel(), Some("mail.poll.option"));
        assert_eq!(option_id.required, Some(true));
        assert!(option_id.index.is_some());
        // user_id
        assert_eq!(field("user_id").comodel(), Some("res.users"));
        // guest_id
        assert_eq!(field("guest_id").comodel(), Some("mail.guest"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailPollVote.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "create",
                "_check_allow_multiple_options",
                "_compute_is_self_vote",
                "_search_is_self_vote",
                "_store_vote_fields",
            ]
        );
        let method = |name: &str| methods.iter().find(|m| m.name == name).unwrap();
        assert!(method("create").flags.create_multi);
        assert_eq!(
            method("_check_allow_multiple_options").flags.constrains,
            vec!["guest_id".to_string(), "user_id".to_string()]
        );
        assert_eq!(
            method("_compute_is_self_vote").flags.depends_context,
            vec!["guest".to_string(), "uid".to_string()]
        );
        assert_eq!(
            method("_compute_is_self_vote").flags.depends,
            vec!["user_id".to_string(), "guest_id".to_string()]
        );
    }
}
