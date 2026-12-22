//! Port of `odoo/addons/base/models/ir_actions.py` lines 443-518 (unit
//! base-ir-actions): `ServerActionHistoryWizard`, the transient wizard to
//! compare and reset server action code, and `IrActionsServerHistory`, the
//! code history of a server action.

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::prelude::*;

/// `server.action.history.wizard` (`models.TransientModel`): a wizard to
/// compare and reset server action code.
pub struct ServerActionHistoryWizard;

impl ModelDef for ServerActionHistoryWizard {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("server.action.history.wizard")
            .description("Server Action History Wizard")
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("action_id", "ir.actions.server"),
            FieldDef::html("code_diff")
                .compute("_compute_code_diff")
                .html_option("sanitize_tags", false),
            FieldDef::text("current_code").related("action_id.code").readonly(true),
            FieldDef::many2one("revision", "ir.actions.server.history")
                .domain("[('action_id', '=', action_id), ('code', '!=', current_code)]")
                .default("_default_revision")
                .required(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_default_revision", history_wizard_default_revision).model(),
            Method::new("_compute_code_diff", history_wizard_compute_code_diff).depends(&["revision"]),
            Method::new("restore_revision", history_wizard_restore_revision),
        ]
    }
}

method! {
    /// `_default_revision()` -- `@api.model` (ir_actions.py:449).
    async fn history_wizard_default_revision(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let default_action_id = recs
            .env()
            .context()
            .get("default_action_id")
            .cloned()
            .unwrap_or(Value::Bool(false));
        // self.env['ir.actions.server'].browse(self.env.context.get('default_action_id', False))
        let action_id = if default_action_id.is_truthy() {
            let db_id = default_action_id
                .as_i64()
                .ok_or_else(|| OdooError::internal("default_action_id must be an id"))?;
            recs.model("ir.actions.server").browse(vec![db_id])
        } else {
            recs.model("ir.actions.server").browse(Vec::<Id>::new())
        };
        let action_key = if action_id.is_empty() { Value::Bool(false) } else { action_id.id()?.to_value() };
        let action_code = if action_id.is_empty() {
            Value::Bool(false)
        } else {
            action_id.get("code").await?
        };
        let domain = Value::Array(vec![
            Value::Array(vec![v!("action_id"), v!("="), action_key]),
            Value::Array(vec![v!("code"), v!("!="), action_code]),
        ]);
        Ok(Ret::Records(
            recs.model("ir.actions.server.history").search(&domain, 0, Some(1), None).await?,
        ))
    }
}

method! {
    /// `_compute_code_diff()` -- `@api.depends("revision")` (ir_actions.py:466).
    async fn history_wizard_compute_code_diff(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for wizard in recs.iter() {
            let rev_code = wizard.recs("revision").await?.get("code").await?;
            let actual_code = wizard.recs("action_id").await?.get("code").await?;
            let has_diff = !actual_code.py_eq(&rev_code);
            let code_diff = if has_diff {
                // wizard.code_diff = get_diff(
                //         (actual_code or "", _("Actual Code")),
                //         (rev_code or "", _("Revision Code")),
                //         dark_color_scheme=request and request.cookies.get("color_scheme") == "dark",
                // ) if has_diff else False
                // `odoo.http.request` is not reachable from a model unit
                // (odoo-http sits above odoo-orm), so the dark color scheme
                // cannot be read here.
                todo!("TODO(port): ir_actions.py:471 uses tools.get_diff and odoo.http.request (unit http-core)")
            } else {
                Value::Bool(false)
            };
            wizard.set("code_diff", code_diff).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `restore_revision()` (ir_actions.py:477).
    async fn history_wizard_restore_revision(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let rev_code = recs.recs("revision").await?.get("code").await?;
        recs.recs("action_id").await?.set("code", rev_code).await?;
        Ok(Ret::None)
    }
}

/// `_max_entries_per_action` (ir_actions.py:486).
pub(crate) const MAX_ENTRIES_PER_ACTION: i64 = 100;

/// `ir.actions.server.history`: the code history of a server action.
pub struct IrActionsServerHistory;

impl ModelDef for IrActionsServerHistory {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.actions.server.history")
            .description("Server Action History")
            .order("create_date desc, id desc")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("action_id", "ir.actions.server").required(true).ondelete("cascade"),
            FieldDef::text("code"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_display_name", server_history_compute_display_name),
            Method::new("_gc_histories", server_history_gc_histories).autovacuum(true),
        ]
    }
}

method! {
    /// `_compute_display_name()` (ir_actions.py:491).
    async fn server_history_compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // self.display_name = False
        for history in recs.iter() {
            history.set("display_name", Value::Bool(false)).await?;
        }
        for history in recs.filtered_field("create_date").await?.iter() {
            let create_date = history.get("create_date").await?;
            let _datetime = create_date
                .as_datetime()
                .ok_or_else(|| OdooError::internal("create_date is not a datetime"))?;
            let _tzinfo = recs.env().tz();
            // locale = get_lang(self.env).code
            // datetime = history.create_date.replace(microsecond=0).replace(tzinfo=UTC)
            // datetime = datetime.astimezone(tzinfo) if tzinfo else datetime
            // date_label = babel.dates.format_datetime(datetime, tzinfo=tzinfo, locale=locale)
            // author = history.create_uid.name
            // history.display_name = "%(date_label)s - %(author)s" % {...}
            // `tools.get_lang` needs `env['res.lang']` (unit tools-a) and the
            // date label needs `babel.dates.format_datetime` (babel is not
            // ported), so the label computation stops here.
            todo!(
                "TODO(port): ir_actions.py:495 uses tools.get_lang and babel.dates.format_datetime \
                 (unit tools-a; babel is not ported)"
            )
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_gc_histories()` -- `@api.autovacuum`: keep at most
    /// `_max_entries_per_action` histories per server action
    /// (ir_actions.py:508).
    async fn server_history_gc_histories(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let result = recs
            ._read_group(
                &Value::Array(Vec::new()),
                &["action_id".to_string()],
                &["id:recordset".to_string()],
                &[Value::Array(vec![v!("__count"), v!(">"), Value::Int(MAX_ENTRIES_PER_ACTION)])],
                0,
                None,
                None,
            )
            .await?;
        let mut to_clean_ids: Vec<Id> = Vec::new();
        for row in result {
            let parts = row
                .as_slice()
                .ok_or_else(|| OdooError::internal("_read_group() did not return tuples"))?;
            let history_ids = parts
                .get(1)
                .and_then(Value::as_slice)
                .map(<[Value]>::to_vec)
                .unwrap_or_default();
            let ids: Vec<Id> = history_ids.iter().filter_map(|value| Id::from_value(value).ok()).collect();
            // history_ids.sorted()[self._max_entries_per_action:]
            let sorted = recs.browse(ids).sorted(None, false).await?;
            for id in sorted.ids().iter().skip(MAX_ENTRIES_PER_ACTION as usize) {
                to_clean_ids.push(id.clone());
            }
        }
        recs.browse(to_clean_ids).unlink().await?;
        Ok(Ret::None)
    }
}
