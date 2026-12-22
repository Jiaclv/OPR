//! Port of `odoo/addons/base/models/ir_ui_view.py` lines 2728-2807
//! (unit base-ir-ui-view-2): `ResetViewArchWizard`, the transient model used
//! to compare and reset views architecture.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::prelude::*;

/// A wizard to compare and reset views architecture (`reset.view.arch.wizard`).
pub struct ResetViewArchWizard;

impl ModelDef for ResetViewArchWizard {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("reset.view.arch.wizard")
            .transient()
            .description("Reset View Architecture Wizard")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("view_id", "ir.ui.view").string("View"),
            FieldDef::char("view_name").string("View Name").related("view_id.name"),
            FieldDef::boolean("has_diff").compute("_compute_arch_diff"),
            FieldDef::html("arch_diff")
                .string("Architecture Diff")
                .readonly(true)
                .compute("_compute_arch_diff")
                .html_option("sanitize_tags", false),
            FieldDef::selection(
                "reset_mode",
                SelectionSpec::Static(vec![
                    ("soft".to_string(), "Restore previous version (soft reset).".to_string()),
                    ("hard".to_string(), "Reset to file version (hard reset).".to_string()),
                    ("other_view".to_string(), "Reset to another view.".to_string()),
                ]),
            )
            .string("Reset Mode")
            .default("soft")
            .required(true),
            FieldDef::many2one("compare_view_id", "ir.ui.view").string("Compare To View"),
            FieldDef::text("arch_to_compare")
                .string("Arch To Compare To")
                .compute("_compute_arch_diff"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("default_get", default_get).model(),
            Method::new("_compute_arch_diff", _compute_arch_diff)
                .depends(&["reset_mode", "view_id", "compare_view_id"]),
            Method::new("reset_view_button", reset_view_button),
        ]
    }
}

method! {
    /// `default_get(fields)` (ir_ui_view.py:2747): pick the active views of
    /// the context as the view and its comparison view.
    pub async fn default_get(
        recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _fields: Option<Vec<String>> = p.opt("fields")?;
        p.done()?;
        // view_ids = (self.env.context.get('active_model') == 'ir.ui.view' and
        //             self.env.context.get('active_ids') or [])
        let context = recs.env().context();
        let active_model_matches = context
            .get("active_model")
            .map(|value| value.as_str() == Some("ir.ui.view"))
            .unwrap_or(false);
        let view_ids: Vec<i64> = match context.get("active_ids").filter(|_| active_model_matches)
        {
            Some(ids) if ids.is_truthy() => Vec::<i64>::from_value(ids)?,
            _ => Vec::new(),
        };
        if view_ids.len() > 2 {
            return Err(OdooError::validation("Can't compare more than two views."));
        }

        let result = cx.call_super(recs, args, kwargs).await?;
        let Ret::Value(mut result) = result else {
            return Err(OdooError::internal("super().default_get() did not return a dict"));
        };
        // result['view_id'] = view_ids and view_ids[0] -- the empty case keeps
        // the falsy `[]` like Python.
        let view_id = if view_ids.is_empty() { v!([]) } else { v!(view_ids[0]) };
        result.insert("view_id".to_string(), view_id);
        if view_ids.len() == 2 {
            result.insert("reset_mode".to_string(), v!("other_view"));
            result.insert("compare_view_id".to_string(), v!(view_ids[1]));
        }
        Ok(Ret::Value(result))
    }
}

/// The inner `get_table_name(view_id)` of `_compute_arch_diff`
/// (ir_ui_view.py:2766).
async fn get_table_name(view: &Records) -> OdooResult<String> {
    let mut name = view.get("display_name").await?.to_string();
    let key = view.get("key").await?;
    let xml_id = view.get("xml_id").await?;
    if key.is_truthy() || xml_id.is_truthy() {
        // span = '<span class="ml-1 font-weight-normal small">(%s)</span>'
        let key_or_xmlid = if key.is_truthy() { key.to_string() } else { xml_id.to_string() };
        name.push_str(&format!(
            "<span class=\"ml-1 font-weight-normal small\">({key_or_xmlid})</span>"
        ));
    }
    Ok(name)
}

method! {
    /// `_compute_arch_diff` (ir_ui_view.py:2761): depending of `reset_mode`,
    /// return the differences between the current view arch and either its
    /// previous arch, its initial arch or another view arch.
    pub async fn _compute_arch_diff(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for view in recs.iter() {
            let mut diff_to: Option<Value> = None;
            let mut diff_to_name = String::new();
            let reset_mode = view.get("reset_mode").await?.to_string();
            let view_id = view.recs("view_id").await?;
            if reset_mode == "soft" {
                diff_to = Some(view_id.get("arch_prev").await?);
                diff_to_name = "Previous Arch".to_string();
            } else if reset_mode == "other_view" {
                let compare_view_id = view.recs("compare_view_id").await?;
                diff_to =
                    Some(compare_view_id.with_context(vals! {"lang": null}).get("arch").await?);
                diff_to_name = Box::pin(get_table_name(&compare_view_id)).await?;
            } else if reset_mode == "hard" && view_id.get("arch_fs").await?.is_truthy() {
                diff_to = Some(
                    view_id
                        .with_context(vals! {"read_arch_from_file": true, "lang": null})
                        .get("arch")
                        .await?,
                );
                diff_to_name = "File Arch".to_string();
            }

            // view.arch_to_compare = diff_to
            view.set("arch_to_compare", diff_to.clone().unwrap_or_else(|| v!(false))).await?;

            let Some(diff_to) = diff_to.filter(|diff_to| diff_to.is_truthy()) else {
                view.set("arch_diff", v!(false)).await?;
                view.set("has_diff", v!(false)).await?;
                continue;
            };
            let view_arch = view_id.with_context(vals! {"lang": null}).get("arch").await?;
            let from_name = if reset_mode == "other_view" {
                Box::pin(get_table_name(&view_id)).await?
            } else {
                "Current Arch".to_string()
            };
            // dark_color_scheme=request and request.cookies.get('color_scheme') == 'dark'
            let dark_color_scheme = dark_color_scheme_from_request();
            let from_text = view_arch.to_string();
            let to_text = diff_to.to_string();
            let diff = odoo_tools::misc::diff::get_diff(
                (&from_text, from_name.as_str()),
                (&to_text, diff_to_name.as_str()),
                None,
                dark_color_scheme,
            );
            view.set("arch_diff", v!(diff)).await?;
            view.set("has_diff", v!(!view_arch.py_eq(&diff_to))).await?;
        }
        Ok(Ret::None)
    }
}

/// `request and request.cookies.get('color_scheme') == 'dark'`
/// (ir_ui_view.py:2797): the request global lives in odoo-http, above the
/// model units, so the port cannot read it here. The call stays lazy -- like
/// Python's `and` -- so the paths that never reach it keep working.
fn dark_color_scheme_from_request() -> bool {
    todo!(
        "TODO(port): ir_ui_view.py:2797 uses odoo.http.request (cookies) -- odoo-http is not \
         a dependency of the model units (integrator: wire it)"
    );
}

method! {
    /// `reset_view_button` (ir_ui_view.py:2801).
    pub async fn reset_view_button(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let reset_mode = recs.get("reset_mode").await?.to_string();
        let view_id = recs.recs("view_id").await?;
        if reset_mode == "other_view" {
            let arch_to_compare = recs.get("arch_to_compare").await?;
            view_id.write(vals! {"arch_db": arch_to_compare}).await?;
        } else {
            view_id.call("reset_arch", &[v!(reset_mode)], &Object::new()).await?;
        }
        Ok(Ret::Value(v!({"type": "ir.actions.act_window_close"})))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::testutil;

    /// `default_get` refuses to compare more than two views
    /// (ir_ui_view.py:2751).
    #[test]
    fn test_default_get_too_many_views() {
        testutil::block_on(async {
        let recs = testutil::wizard_default_get_recs(vals! {
            "active_model": "ir.ui.view",
            "active_ids": v!([1, 2, 3]),
        });
        let err =
            recs.call("default_get", &[v!(["view_id"])], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("Can't compare more than two views."), "{err}");
        });
    }

    /// `default_get` fills view_id / reset_mode / compare_view_id for two
    /// active views (ir_ui_view.py:2753-2757).
    #[test]
    fn test_default_get_two_views() {
        testutil::block_on(async {
        let recs = testutil::wizard_default_get_recs(vals! {
            "active_model": "ir.ui.view",
            "active_ids": v!([11, 22]),
        });
        let ret = recs.call("default_get", &[v!(["view_id"])], &Object::new()).await.unwrap();
        let Ret::Value(result) = ret else { panic!("expected a dict") };
        assert_eq!(result.get("view_id"), Some(&v!(11)));
        assert_eq!(result.get("reset_mode"), Some(&v!("other_view")));
        assert_eq!(result.get("compare_view_id"), Some(&v!(22)));
        });
    }

    /// Outside a view context, only the default `view_id` (falsy) is set.
    #[test]
    fn test_default_get_no_active_views() {
        testutil::block_on(async {
        let recs = testutil::wizard_default_get_recs(vals! {
            "active_model": "res.partner",
            "active_ids": v!([1]),
        });
        let ret = recs.call("default_get", &[], &Object::new()).await.unwrap();
        let Ret::Value(result) = ret else { panic!("expected a dict") };
        assert_eq!(result.get("view_id"), Some(&v!([])));
        assert_eq!(result.get("reset_mode"), None, "the base default_get wins");
        assert_eq!(result.get("compare_view_id"), None);
        });
    }
}
