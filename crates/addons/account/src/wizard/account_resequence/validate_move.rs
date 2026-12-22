//! Port of `odoo/addons/account/wizard/account_validate_account_move.py`
//! (unit account-wiz-account_resequence): `ValidateAccountMove`
//! (`validate.account.move`), the transient wizard that posts the journal
//! entries selected on the accounting dashboard.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldArgs, FieldDef};
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{command_set, py_or, rec_ids_value, ret_value};

// ---------------------------------------------------------------------------
// `ValidateAccountMove` (account_validate_account_move.py:5-79).
// ---------------------------------------------------------------------------

/// `class ValidateAccountMove(models.TransientModel)` (account_validate_account_move.py:5):
/// "Validate Journal Entry"
pub struct ValidateAccountMove;

impl ModelDef for ValidateAccountMove {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("validate.account.move") // _name
            .description("Validate Journal Entry") // _description
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2many("move_ids", "account.move", "", "", ""),
            FieldDef::boolean("force_post")
                .string("Force")
                .help("Entries in the future are set to be auto-posted by default. Check this checkbox to post them now."),
            FieldDef::boolean("display_force_post").compute("_compute_display_force_post"),
            FieldDef::boolean("force_hash").string("Force Hash"),
            FieldDef::boolean("display_force_hash").compute("_compute_display_force_hash"),
            FieldDef::boolean("is_entries").compute("_compute_is_entries"),
            one2many_no_inverse("abnormal_date_partner_ids", "res.partner")
                .compute("_compute_abnormal_date_partner_ids"),
            FieldDef::boolean("ignore_abnormal_date"),
            one2many_no_inverse("abnormal_amount_partner_ids", "res.partner")
                .compute("_compute_abnormal_amount_partner_ids"),
            FieldDef::boolean("ignore_abnormal_amount"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_display_force_post", _compute_display_force_post).depends(&["move_ids"]),
            Method::new("_compute_display_force_hash", _compute_display_force_hash).depends(&["move_ids"]),
            Method::new("_compute_is_entries", _compute_is_entries).depends(&["move_ids"]),
            Method::new("_compute_abnormal_date_partner_ids", _compute_abnormal_date_partner_ids).depends(&["move_ids"]),
            Method::new("_compute_abnormal_amount_partner_ids", _compute_abnormal_amount_partner_ids)
                .depends(&["move_ids"]),
            Method::new("default_get", default_get).model(),
            Method::new("validate_move", validate_move),
        ]
    }
}

/// `fields.One2many(comodel_name=...)` without `inverse_name`: legal for a
/// computed field (Python only needs the inverse on stored one2many fields,
/// fields_relational.py:919-945). The builder of `FieldDef` always sets one,
/// so the one2many args are written by hand here (the account_move_send_wizard
/// unit carries the same local helper).
fn one2many_no_inverse(name: &str, comodel: &str) -> FieldDef {
    let mut field = FieldDef::one2many(name, comodel, ""); // the empty inverse is replaced below
    field.args = FieldArgs::One2many {
        comodel: Some(comodel.to_string()),
        inverse_name: None, // Python: no `inverse_name`
        domain: DomainSpec::None,
        context: None,
        check_company: None,
        bypass_search_access: None,
    };
    field
}

method! {
    /// `_compute_display_force_post(self)` (account_validate_account_move.py:21),
    /// `@api.depends('move_ids')`: whether some move is dated after today.
    pub async fn _compute_display_force_post(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let today = date_context_today(recs, None).await?;
        let today = Value::from(today);
        for wizard in recs.iter() {
            // `wizard.move_ids.filtered(lambda m: (m.date or m.invoice_date or today) > today)`
            let move_ids = wizard.recs("move_ids").await?;
            let mut has_future = false;
            for mv in move_ids.iter() {
                let date = py_or(&mv.get("date").await?, &py_or(&mv.get("invoice_date").await?, &today));
                if date.py_cmp(&today) == Some(std::cmp::Ordering::Greater) {
                    has_future = true;
                    break;
                }
            }
            wizard.set("display_force_post", Value::Bool(has_future)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_force_hash(self)` (account_validate_account_move.py:27),
    /// `@api.depends('move_ids')`: whether some move belongs to a hash-restricted
    /// journal.
    pub async fn _compute_display_force_hash(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let restricted = wizard.recs("move_ids").await?.filtered_field("restrict_mode_hash_table").await?;
            wizard.set("display_force_hash", Value::Bool(!restricted.is_empty())).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_entries(self)` (account_validate_account_move.py:32),
    /// `@api.depends('move_ids')`: whether some selected move is a pure entry.
    pub async fn _compute_is_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let mut is_entries = false;
            for move_type in wizard.recs("move_ids").await?.mapped("move_type").await? {
                if move_type.as_str() == Some("entry") {
                    is_entries = true;
                    break;
                }
            }
            wizard.set("is_entries", Value::Bool(is_entries)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_abnormal_date_partner_ids(self)` (account_validate_account_move.py:37),
    /// `@api.depends('move_ids')`.
    pub async fn _compute_abnormal_date_partner_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let partners = wizard
                .recs("move_ids")
                .await?
                .filtered_field("abnormal_date_warning")
                .await?
                .mapped_recs("partner_id")
                .await?;
            wizard.set("abnormal_date_partner_ids", rec_ids_value(&partners)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_abnormal_amount_partner_ids(self)` (account_validate_account_move.py:42),
    /// `@api.depends('move_ids')`.
    pub async fn _compute_abnormal_amount_partner_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let partners = wizard
                .recs("move_ids")
                .await?
                .filtered_field("abnormal_amount_warning")
                .await?
                .mapped_recs("partner_id")
                .await?;
            wizard.set("abnormal_amount_partner_ids", rec_ids_value(&partners)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `default_get(self, fields)` (account_validate_account_move.py:47),
    /// `@api.model` — extends 'base': the draft moves of the active record.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.opt("fields")?
            .ok_or_else(|| OdooError::internal("default_get() missing 1 required positional argument: 'fields'"))?;
        p.done()?;
        let mut result = super::ret_object(cx.call_super(recs, args, kwargs).await?, "default_get")?;
        if fields.iter().any(|name| name == "move_ids") && !result.get("move_ids").is_some_and(Value::is_truthy) {
            let context = recs.env().context();
            let domain = if context.get("active_model").and_then(Value::as_str) == Some("account.move") {
                let active_ids = context.get("active_ids").cloned().unwrap_or_else(|| v!([]));
                v!([v!(["id", "in", active_ids]), v!(["state", "=", "draft"])])
            } else if context.get("active_model").and_then(Value::as_str) == Some("account.journal") {
                let active_id = context.get("active_id").cloned().unwrap_or(Value::Bool(false));
                v!([v!(["journal_id", "=", active_id]), v!(["state", "=", "draft"])])
            } else {
                return Err(OdooError::user("Missing 'active_model' in context."));
            };
            let moves = recs.model("account.move").search(&domain, 0, None, None).await?;
            let moves = moves.filtered_field("line_ids").await?;
            if moves.is_empty() {
                return Err(OdooError::user("There are no journal items in the draft state to post."));
            }
            result.insert("move_ids".to_string(), v!([command_set(moves.int_ids()?)]));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `validate_move(self)` (account_validate_account_move.py:64): post the
    /// selected moves, with the wizard switches applied first.
    pub async fn validate_move(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `self.abnormal_amount_partner_ids.ignore_abnormal_invoice_amount = True`
        // — a write on the partner records (the field lives on the partner
        // models of the other units).
        if recs.get("ignore_abnormal_amount").await?.is_truthy() {
            let partners = recs.recs("abnormal_amount_partner_ids").await?;
            partners
                .call("write", &[v!({"ignore_abnormal_invoice_amount": true})], &Object::new())
                .await?;
        }
        if recs.get("ignore_abnormal_date").await?.is_truthy() {
            let partners = recs.recs("abnormal_date_partner_ids").await?;
            partners
                .call("write", &[v!({"ignore_abnormal_invoice_date": true})], &Object::new())
                .await?;
        }
        if recs.get("force_post").await?.is_truthy() {
            recs.recs("move_ids").await?.set("auto_post", v!("no")).await?;
        }
        let move_ids = recs.recs("move_ids").await?;
        let moves_to_post = if recs.get("force_hash").await?.is_truthy() {
            move_ids.clone()
        } else {
            move_ids
                .filtered_field("restrict_mode_hash_table")
                .await?
                .difference(&move_ids)?
        };
        // `moves_to_post._post(not self.force_post)` — account.move is ported
        // by the models units: called dynamically, as Python does.
        let not_force_post = !recs.get("force_post").await?.is_truthy();
        moves_to_post
            .call("_post", &[Value::from(not_force_post)], &Object::new())
            .await?;

        // `if autopost_bills_wizard := moves_to_post._show_autopost_bills_wizard():`
        let autopost_bills_wizard = ret_value(
            moves_to_post.call("_show_autopost_bills_wizard", &[], &Object::new()).await?,
            "account.move._show_autopost_bills_wizard",
        )?;
        if autopost_bills_wizard.is_truthy() {
            return Ok(Ret::Value(autopost_bills_wizard));
        }
        Ok(Ret::Value(v!({"type": "ir.actions.act_window_close"})))
    }
}

/// The classes of this unit file, for `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ValidateAccountMove)]
}
