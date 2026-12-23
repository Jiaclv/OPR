//! Port of `odoo/addons/mail/models/mail_poll_option.py` (unit
//! mail-mdl-mail_message_link_preview): `MailPollOption`
//! (`mail.poll.option`).

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::records::Records;

/// `class MailPollOption(models.Model)` (mail_poll_option.py:10):
/// `_name = 'mail.poll.option'`.
pub struct MailPollOption;

impl ModelDef for MailPollOption {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // _description, _name
        ModelMeta::new("mail.poll.option").description("Poll option").sql_constraint(SqlConstraint::new(
            // _check_option_label = models.Constraint(...)
            "_check_option_label",
            "CHECK (TRIM(option_label) <> '')",
            "Options must have a non-empty option label.",
        ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // number_of_votes = fields.Integer(compute="_compute_number_of_votes")
            FieldDef::integer("number_of_votes").compute("_compute_number_of_votes"),
            // option_emoji = fields.Char(string="Emoji", help="Emoji of the poll option")
            FieldDef::char("option_emoji").string("Emoji").help("Emoji of the poll option"),
            // option_label = fields.Char(string="Label", required=True,
            //     help="Label of the poll option")
            FieldDef::char("option_label").string("Label").required(true).help("Label of the poll option"),
            // poll_id = fields.Many2one("mail.poll", ondelete="cascade", required=True, index=True)
            FieldDef::many2one("poll_id", "mail.poll")
                .ondelete("cascade")
                .required(true)
                .index(true),
            // selected_by_self = fields.Boolean(compute="_compute_selected_by_self")
            FieldDef::boolean("selected_by_self").compute("_compute_selected_by_self"),
            // vote_ids = fields.One2many("mail.poll.vote", "option_id")
            FieldDef::one2many("vote_ids", "mail.poll.vote", "option_id"),
            // vote_percentage = fields.Integer(compute="_compute_vote_percentage")
            FieldDef::integer("vote_percentage").compute("_compute_vote_percentage"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("write", write),
            // @api.depends_context("guest", "uid") + @api.depends("vote_ids")
            Method::new("_compute_selected_by_self", _compute_selected_by_self)
                .depends_context(&["guest", "uid"])
                .depends(&["vote_ids"]),
            // @api.depends("vote_ids")
            Method::new("_compute_number_of_votes", _compute_number_of_votes).depends(&["vote_ids"]),
            // @api.depends("poll_id.option_ids.number_of_votes")
            Method::new("_compute_vote_percentage", _compute_vote_percentage)
                .depends(&["poll_id.option_ids.number_of_votes"]),
            Method::new("_store_poll_option_fields", _store_poll_option_fields),
        ]
    }
}

method! {
    /// `write(self, vals)` (mail_poll_option.py:26): the poll of an option is
    /// immutable.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Value = p.get("vals", Value::Null)?;
        p.done()?;
        let vals = Object::from_value(&vals)?;
        // if "poll_id" in vals:
        if vals.contains_key("poll_id") {
            // raise UserError(self.env._('Cannot change the poll linked to the following
            //     options: %(options)s.', options=format_list(self.env,
            //     self.mapped("option_label"))))
            let labels = recs.mapped("option_label").await?;
            let options = super::format_list(&labels)?;
            return Err(OdooError::user(format!(
                "Cannot change the poll linked to the following options: {options}."
            )));
        }
        // return super().write(vals)
        cx.call_super(recs, &[Value::Object(vals)], kwargs).await
    }
}

method! {
    /// `_compute_selected_by_self(self)` (mail_poll_option.py:38),
    /// `@api.depends_context("guest", "uid")`, `@api.depends("vote_ids")`.
    pub async fn _compute_selected_by_self(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // user, guest = self.env["res.users"]._get_current_persona()
        let (user, guest) = super::current_persona(recs).await?;
        // if not guest and not user:
        //     self.selected_by_self = False
        //     return
        if user.is_none() && guest.is_none() {
            recs.set("selected_by_self", false).await?;
            return Ok(Ret::None);
        }
        compute_selected_by_self_for(recs, user.as_ref(), guest.as_ref()).await
    }
}

/// The persona branch of `_compute_selected_by_self`
/// (mail_poll_option.py:43-50).
async fn compute_selected_by_self_for(
    recs: &Records,
    user: Option<&Records>,
    guest: Option<&Records>,
) -> OdooResult<Ret> {
    // domain = Domain("option_id", "in", self.ids)
    let mut domain = Domain::condition(
        "option_id",
        "in",
        CondValue::from_value(Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>())),
    );
    if let Some(user) = user {
        // domain &= Domain("user_id", "=", self.env.user.id)
        domain = domain.and_(Domain::condition(
            "user_id",
            "=",
            CondValue::from_value(user.id()?.to_value()),
        ));
    } else if let Some(guest) = guest {
        // domain &= Domain("guest_id", "=", guest.id)
        domain = domain.and_(Domain::condition(
            "guest_id",
            "=",
            CondValue::from_value(guest.id()?.to_value()),
        ));
    }
    // selected_options = self.env["mail.poll.vote"].search_fetch(domain).option_id
    let votes = recs
        .model("mail.poll.vote")
        .search_fetch(&Value::from_vec(domain.iter_legacy()), None, 0, None, None)
        .await?;
    let selected_options = votes.mapped_recs("option_id").await?;
    // for option in self:
    //     option.selected_by_self = option in selected_options
    for option in recs.iter() {
        option
            .set("selected_by_self", selected_options.contains(&option)?)
            .await?;
    }
    Ok(Ret::None)
}

method! {
    /// `_compute_number_of_votes(self)` (mail_poll_option.py:53),
    /// `@api.depends("vote_ids")`.
    pub async fn _compute_number_of_votes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // count_by_option = dict(self.env["mail.poll.vote"]._read_group(
        //     [("option_id", "in", self.ids)], ["option_id"], ["__count"]))
        let domain = v!([v!(["option_id", "in", super::ids_value_list(recs)?])]);
        let result = recs
            .model("mail.poll.vote")
            .read_group(&domain, &["option_id".to_string()], &["__count".to_string()], &[], 0, None, None)
            .await?;
        // the relational groupby values are ids (contract §13)
        let mut count_by_option: HashMap<i64, i64> = HashMap::new();
        for row in &result {
            if let Some([option_id, count]) = row.as_slice() {
                count_by_option.insert(option_id.as_i64().unwrap_or_default(), count.as_i64().unwrap_or(0));
            }
        }
        // for option in self:
        //     option.number_of_votes = count_by_option.get(option, 0)
        for option in recs.iter() {
            let option_id = option.id()?.as_i64().unwrap_or_default();
            option
                .set("number_of_votes", count_by_option.get(&option_id).copied().unwrap_or(0))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_vote_percentage(self)` (mail_poll_option.py:63),
    /// `@api.depends("poll_id.option_ids.number_of_votes")`: Use the largest
    /// remainder method to compute whole number vote percentages.
    /// Do not force 100% when options are tied to avoid skewing results.
    pub async fn _compute_vote_percentage(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // percentage_by_option = {}
        let mut percentage_by_option: HashMap<i64, i64> = HashMap::new();
        // for poll in self.poll_id:
        for poll in recs.mapped_recs("poll_id").await?.iter() {
            let option_ids = poll.recs("option_ids").await?;
            // vote_data: per option (id, number_of_votes)
            let mut vote_data: Vec<(i64, i64)> = Vec::new();
            for option in option_ids.iter() {
                let id = option.id()?.as_i64().unwrap_or_default();
                let votes = option.get("number_of_votes").await?.to_i64().unwrap_or(0);
                vote_data.push((id, votes));
            }
            for (id, percentage) in largest_remainder_percentages(&vote_data) {
                percentage_by_option.insert(id, percentage);
            }
        }
        // for option in self:
        //     option.vote_percentage = percentage_by_option[option]
        for option in recs.iter() {
            let option_id = option.id()?.as_i64().unwrap_or_default();
            let Some(percentage) = percentage_by_option.get(&option_id) else {
                return Err(OdooError::internal(format!(
                    "_compute_vote_percentage: no percentage for option {option_id} (KeyError)"
                )));
            };
            option.set("vote_percentage", *percentage).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_store_poll_option_fields(self, res)` (mail_poll_option.py:99): the
    /// fields the discuss `Store` reads on a poll option.
    ///
    /// TODO(port): the body needs `mail.tools.discuss.Store.FieldList`, not
    /// ported yet (mail tools unit); the `res` parameter will then carry the
    /// field list instead of a plain value.
    pub async fn _store_poll_option_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): mail_poll_option.py:99 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

/// The largest remainder method of `_compute_vote_percentage`
/// (mail_poll_option.py:64-95) for one poll: given the `(option id,
/// number_of_votes)` pairs of its options, return the whole-number percentage
/// of every option.
///
/// Python sorts the data by `(-fractional_remainder, option.id)` and
/// distributes the missing points down the list, but stops at the first pair
/// of options tied on votes (`i + 1 == len(vote_data)` or equal vote counts),
/// to avoid skewing the results.
fn largest_remainder_percentages(vote_data: &[(i64, i64)]) -> Vec<(i64, i64)> {
    // total_votes = sum(option.number_of_votes for option in poll.option_ids)
    let total_votes: i64 = vote_data.iter().map(|(_id, votes)| *votes).sum();
    // per option: (fractional_remainder, id, rounded_percentage, votes_count)
    let mut vote_data: Vec<(f64, i64, i64, i64)> = vote_data
        .iter()
        .map(|&(id, votes)| {
            // exact_percentage = (100 * option.number_of_votes / total_votes) if
            //     total_votes else 0
            let exact_percentage = if total_votes != 0 {
                100.0 * votes as f64 / total_votes as f64
            } else {
                0.0
            };
            // rounded_percentage = int(exact_percentage) — Python truncates
            // toward zero
            let rounded_percentage = exact_percentage as i64;
            let fractional_remainder = exact_percentage - rounded_percentage as f64;
            (fractional_remainder, id, rounded_percentage, votes)
        })
        .collect();
    // vote_data.sort(key=lambda d: (-d["fractional_remainder"], d["option"].id))
    vote_data.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });
    // total_rounded = sum(d["rounded_percentage"] for d in vote_data)
    let total_rounded: i64 = vote_data.iter().map(|d| d.2).sum();
    // for i in range(100 - total_rounded):
    for i in 0..(100 - total_rounded).max(0) {
        let index = i as usize;
        // if (i + 1 == len(vote_data)
        //     or vote_data[i]["votes_count"] == vote_data[i + 1]["votes_count"]):
        //     break  # Do not skew the results when two options are tied
        if index + 1 == vote_data.len() || vote_data[index].3 == vote_data[index + 1].3 {
            break;
        }
        // vote_data[i]["rounded_percentage"] += 1
        vote_data[index].2 += 1;
    }
    vote_data.sort_by_key(|&(_remainder, id, _rounded, _votes)| id);
    vote_data.into_iter().map(|(_remainder, id, rounded, _votes)| (id, rounded)).collect()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let def = MailPollOption;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.poll.option"));
        assert_eq!(meta.description.as_deref(), Some("Poll option"));
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "_check_option_label");
        assert_eq!(meta.sql_constraints[0].definition, "CHECK (TRIM(option_label) <> '')");
        assert_eq!(meta.sql_constraints[0].message, "Options must have a non-empty option label.");

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "number_of_votes", "option_emoji", "option_label", "poll_id", "selected_by_self",
                "vote_ids", "vote_percentage",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // number_of_votes: Integer(compute=...)
        assert_eq!(
            field("number_of_votes").compute.as_ref().and_then(|c| c.as_name()),
            Some("_compute_number_of_votes")
        );
        // option_label: Char(string="Label", required=True)
        assert_eq!(field("option_label").string.as_deref(), Some("Label"));
        assert_eq!(field("option_label").required, Some(true));
        // poll_id: Many2one("mail.poll", ondelete="cascade", required=True, index=True)
        let poll_id = field("poll_id");
        assert_eq!(poll_id.comodel(), Some("mail.poll"));
        assert_eq!(poll_id.required, Some(true));
        assert!(poll_id.index.is_some());
        // vote_ids: One2many("mail.poll.vote", "option_id")
        assert_eq!(field("vote_ids").comodel(), Some("mail.poll.vote"));
        assert!(matches!(
            &field("vote_ids").args,
            odoo_orm::fields::FieldArgs::One2many { inverse_name, .. } if inverse_name.as_deref() == Some("option_id")
        ));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailPollOption.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "write",
                "_compute_selected_by_self",
                "_compute_number_of_votes",
                "_compute_vote_percentage",
                "_store_poll_option_fields",
            ]
        );
        let method = |name: &str| methods.iter().find(|m| m.name == name).unwrap();
        assert_eq!(
            method("_compute_selected_by_self").flags.depends_context,
            vec!["guest".to_string(), "uid".to_string()]
        );
        assert_eq!(method("_compute_selected_by_self").flags.depends, vec!["vote_ids".to_string()]);
        assert_eq!(
            method("_compute_vote_percentage").flags.depends,
            vec!["poll_id.option_ids.number_of_votes".to_string()]
        );
    }

    /// The largest remainder method (mail_poll_option.py:64-95), on the
    /// examples its Python behaviour gives.
    #[test]
    fn test_largest_remainder_percentages() {
        // one vote per option: all tied on votes, the distribution loop breaks
        // immediately (mail_poll_option.py:92) and the sum stays 99
        assert_eq!(
            largest_remainder_percentages(&[(1, 1), (2, 1), (3, 1)]),
            vec![(1, 33), (2, 33), (3, 33)]
        );
        // clean division: nothing to distribute
        assert_eq!(
            largest_remainder_percentages(&[(1, 3), (2, 1)]),
            vec![(1, 75), (2, 25)]
        );
        // exact 100% already
        assert_eq!(
            largest_remainder_percentages(&[(1, 1), (2, 1), (3, 1), (4, 1)]),
            vec![(1, 25), (2, 25), (3, 25), (4, 25)]
        );
        // tied options are not skewed: the loop breaks at the first tie
        assert_eq!(
            largest_remainder_percentages(&[(1, 2), (2, 2), (3, 2), (4, 1)]),
            vec![(1, 28), (2, 28), (3, 28), (4, 14)]
        );
        // untied options receive the missing point down the list: the order is
        // by decreasing fractional remainder, so option 2 (frac .5714) takes it
        assert_eq!(
            largest_remainder_percentages(&[(1, 4), (2, 2), (3, 1)]),
            vec![(1, 57), (2, 29), (3, 14)]
        );
        // the candidates first in line are the tied one-vote options, so the
        // distribution breaks immediately and the sum stays 98
        assert_eq!(
            largest_remainder_percentages(&[(1, 3), (2, 1), (3, 1), (4, 1)]),
            vec![(1, 50), (2, 16), (3, 16), (4, 16)]
        );
        // no vote at all: every option gets 0
        assert_eq!(
            largest_remainder_percentages(&[(1, 0), (2, 0)]),
            vec![(1, 0), (2, 0)]
        );
    }
}
