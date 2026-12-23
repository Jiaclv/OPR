//! Port of `odoo/addons/mail/models/mail_poll.py` (unit
//! mail-mdl-mail_message_link_preview): `PollValues` and `MailPoll`
//! (`mail.poll`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::records::Records;

/// `class PollValues(dict)` (mail_poll.py:8): Dict flagging context values as
/// set by the server, so clients can't forge them.
///
/// The port has no `dict` subclass to describe (a plain `Value` object carries
/// the values); the flag itself is part of the discuss `Store`, not ported yet.
///
/// `class MailPoll(models.Model)` (mail_poll.py:12): `_name = 'mail.poll'`.
pub struct MailPoll;

impl ModelDef for MailPoll {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // _description, _name
        ModelMeta::new("mail.poll")
            .description("Poll")
            // _unique_start_message_id = models.Constraint("UNIQUE(start_message_id)", ...)
            .sql_constraint(SqlConstraint::new(
                "_unique_start_message_id",
                "UNIQUE(start_message_id)",
                "A start message can only be linked to one poll.",
            ))
            // _unique_end_message_id = models.Constraint("UNIQUE(end_message_id)", ...)
            .sql_constraint(SqlConstraint::new(
                "_unique_end_message_id",
                "UNIQUE(end_message_id)",
                "An end message can only be linked to one poll.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // allow_multiple_options = fields.Boolean()
            FieldDef::boolean("allow_multiple_options"),
            // end_message_id = fields.Many2one("mail.message", ondelete="cascade", index=True)
            FieldDef::many2one("end_message_id", "mail.message").ondelete("cascade").index(true),
            // option_ids = fields.One2many("mail.poll.option", "poll_id", required=True)
            FieldDef::one2many("option_ids", "mail.poll.option", "poll_id").required(true),
            // poll_end_dt = fields.Datetime(index=True)
            FieldDef::datetime("poll_end_dt").index(true),
            // poll_question = fields.Char(required=True)
            FieldDef::char("poll_question").required(true),
            // start_message_id = fields.Many2one("mail.message", ondelete="cascade",
            //     required=True, index=True)
            FieldDef::many2one("start_message_id", "mail.message")
                .ondelete("cascade")
                .required(true)
                .index(true),
            // winning_option_id = fields.Many2one("mail.poll.option",
            //     compute="_compute_winning_option_ids")
            FieldDef::many2one("winning_option_id", "mail.poll.option").compute("_compute_winning_option_ids"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends("end_message_id", "option_ids.vote_percentage")
            Method::new("_compute_winning_option_ids", _compute_winning_option_ids)
                .depends(&["end_message_id", "option_ids.vote_percentage"]),
            // @api.constrains("option_ids")
            Method::new("_check_option_ids", _check_option_ids).constrains(&["option_ids"]),
            Method::new("_store_poll_fields", _store_poll_fields),
            Method::new("_end_and_notify", _end_and_notify),
            // @api.model
            Method::new("_end_expired_polls", _end_expired_polls).model(),
            // @api.ondelete(at_uninstall=False)
            Method::new("_poll_on_delete", _poll_on_delete).ondelete(false),
        ]
    }
}

method! {
    /// `_compute_winning_option_ids(self)` (mail_poll.py:34),
    /// `@api.depends("end_message_id", "option_ids.vote_percentage")`.
    pub async fn _compute_winning_option_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // ongoing_polls = self.filtered(lambda poll: not poll.end_message_id)
        let ongoing_polls = recs
            .filtered(|poll| {
                Box::pin(async move { Ok(!poll.get("end_message_id").await?.is_truthy()) })
            })
            .await?;
        // ongoing_polls.winning_option_id = None
        ongoing_polls.set("winning_option_id", Value::Null).await?;
        // for poll in self - ongoing_polls:
        for poll in recs.difference(&ongoing_polls)?.iter() {
            let option_ids = poll.recs("option_ids").await?;
            // max_vote = max((option.vote_percentage for option in poll.option_ids), default=0)
            let mut max_vote = 0i64;
            for option in option_ids.iter() {
                let percentage = option.get("vote_percentage").await?.to_i64().unwrap_or(0);
                if percentage > max_vote {
                    max_vote = percentage;
                }
            }
            // winners = [option for option in poll.option_ids
            //     if option.vote_percentage == max_vote and option.vote_percentage > 0]
            let mut winners: Vec<Records> = Vec::new();
            for option in option_ids.iter() {
                let percentage = option.get("vote_percentage").await?.to_i64().unwrap_or(0);
                if percentage == max_vote && percentage > 0 {
                    winners.push(option);
                }
            }
            // poll.winning_option_id = winners[0] if len(winners) == 1 else None
            if winners.len() == 1 {
                poll.set("winning_option_id", winners[0].id()?.to_value()).await?;
            } else {
                poll.set("winning_option_id", Value::Null).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_option_ids(self)` (mail_poll.py:50), `@api.constrains("option_ids")`.
    pub async fn _check_option_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // if any(len(poll.option_ids) < 2 for poll in self):
        for poll in recs.iter() {
            if (poll.recs("option_ids").await?).len() < 2 {
                // raise ValidationError(self.env._("At least two options are required"))
                return Err(OdooError::validation("At least two options are required"));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_store_poll_fields(self, res, *, with_start_message_id=True)`
    /// (mail_poll.py:54): the fields the discuss `Store` reads on a poll.
    ///
    /// TODO(port): the body needs `mail.tools.discuss.Store.FieldList`, not
    /// ported yet (mail tools unit); the `res` parameter will then carry the
    /// field list instead of a plain value.
    pub async fn _store_poll_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        let _with_start_message_id: bool = p.get("with_start_message_id", true)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): mail_poll.py:54 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_end_and_notify(self)` (mail_poll.py:61): close the polls, post the
    /// end message on their thread and notify the bus.
    pub async fn _end_and_notify(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `thread_by_message = self.start_message_id._record_by_message()` —
        // the registered wire form of `_record_by_message` (unit
        // mail-mdl-mail_message_2) carries `{message_id: [ids]}` without the
        // model name, so the thread recordsets cannot be decoded; the whole
        // body then needs `mail.tools.discuss.Store.Stores` (mail tools unit).
        let _ = recs;
        todo!("TODO(port): mail_poll.py:61 uses mail.message._record_by_message (unit mail-mdl-mail_message_2, wire form lacks the model name) and mail.tools.discuss.Store.Stores (mail tools unit)")
    }
}

method! {
    /// `_end_expired_polls(self)` (mail_poll.py:75), `@api.model`: close the
    /// polls whose end date has come.
    pub async fn _end_expired_polls(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self.env["mail.poll"].search_fetch(
        //     [("poll_end_dt", "<=", "now"), ("end_message_id", "=", None)],
        // )._end_and_notify()
        let domain = v!([
            v!(["poll_end_dt", "<=", "now"]),
            v!(["end_message_id", "=", null]),
        ]);
        let polls = recs.model("mail.poll").search_fetch(&domain, None, 0, None, None).await?;
        polls.call("_end_and_notify", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_poll_on_delete(self)` (mail_poll.py:81), `@api.ondelete(at_uninstall=False)`:
    /// notify the threads of the deleted polls' messages.
    pub async fn _poll_on_delete(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `thread_by_message = (self.start_message_id | self.end_message_id)
        //     ._record_by_message()` — see `_end_and_notify` for the wire-form
        // and Store gaps.
        let _ = recs;
        todo!("TODO(port): mail_poll.py:81 uses mail.message._record_by_message (unit mail-mdl-mail_message_2, wire form lacks the model name) and mail.tools.discuss.Store.Stores (mail tools unit)")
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
        let def = MailPoll;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // _description, _name, the two UNIQUE constraints
        assert_eq!(meta.name.as_deref(), Some("mail.poll"));
        assert_eq!(meta.description.as_deref(), Some("Poll"));
        assert_eq!(meta.sql_constraints.len(), 2);
        assert_eq!(meta.sql_constraints[0].name, "_unique_start_message_id");
        assert_eq!(meta.sql_constraints[0].definition, "UNIQUE(start_message_id)");
        assert_eq!(
            meta.sql_constraints[0].message,
            "A start message can only be linked to one poll."
        );
        assert_eq!(meta.sql_constraints[1].name, "_unique_end_message_id");

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "allow_multiple_options", "end_message_id", "option_ids", "poll_end_dt",
                "poll_question", "start_message_id", "winning_option_id",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // option_ids: One2many("mail.poll.option", "poll_id", required=True)
        let option_ids = field("option_ids");
        assert_eq!(option_ids.comodel(), Some("mail.poll.option"));
        assert_eq!(option_ids.required, Some(true));
        assert!(matches!(
            &option_ids.args,
            odoo_orm::fields::FieldArgs::One2many { inverse_name, .. } if inverse_name.as_deref() == Some("poll_id")
        ));
        // poll_question: Char(required=True) — no explicit label
        assert_eq!(field("poll_question").string, None);
        assert_eq!(field("poll_question").required, Some(true));
        // start_message_id: Many2one("mail.message", ondelete="cascade", required=True, index=True)
        let start_message_id = field("start_message_id");
        assert_eq!(start_message_id.comodel(), Some("mail.message"));
        assert_eq!(start_message_id.required, Some(true));
        assert!(start_message_id.index.is_some());
        assert!(matches!(
            &start_message_id.args,
            odoo_orm::fields::FieldArgs::Many2one { ondelete: Some(policy), .. } if policy == "cascade"
        ));
        // winning_option_id: Many2one("mail.poll.option", compute=...)
        let winning_option_id = field("winning_option_id");
        assert_eq!(winning_option_id.comodel(), Some("mail.poll.option"));
        assert_eq!(
            winning_option_id.compute.as_ref().and_then(|c| c.as_name()),
            Some("_compute_winning_option_ids")
        );
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailPoll.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_winning_option_ids",
                "_check_option_ids",
                "_store_poll_fields",
                "_end_and_notify",
                "_end_expired_polls",
                "_poll_on_delete",
            ]
        );
        let method = |name: &str| methods.iter().find(|m| m.name == name).unwrap();
        assert_eq!(
            method("_compute_winning_option_ids").flags.depends,
            vec!["end_message_id".to_string(), "option_ids.vote_percentage".to_string()]
        );
        assert_eq!(method("_check_option_ids").flags.constrains, vec!["option_ids".to_string()]);
        assert!(method("_end_expired_polls").flags.model);
        assert!(!method("_poll_on_delete").flags.ondelete.as_ref().unwrap().at_uninstall);
    }
}
