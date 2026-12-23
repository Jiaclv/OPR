//! Port of `odoo/addons/mail/models/ir_ui_menu.py` (unit
//! mail-mdl-ir_ui_menu): the `IrUiMenu` extension of `ir.ui.menu`.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class IrUiMenu(models.Model)` (ir_ui_menu.py:9): `_inherit = 'ir.ui.menu'`.
pub struct IrUiMenu;

impl ModelDef for IrUiMenu {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.ui.menu"]) // _inherit, no _name
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_get_best_backend_root_menu_id_for_model", _get_best_backend_root_menu_id_for_model)
                .model(),
        ]
    }
}

method! {
    /// `_get_best_backend_root_menu_id_for_model(res_model)` (ir_ui_menu.py:13),
    /// `@api.model`: get the best menu root id for the given res_model and the
    /// access rights of the user.
    ///
    /// When a link to a model was sent to a user it was targeting a page without
    /// menu, so it was hard for the user to act on it.
    /// The goal of this method is to find the best suited menu to display on a
    /// page of a given model.
    ///
    /// Technically, the method tries to find a menu root which has a sub menu
    /// visible to the user that has an action linked to the given model.
    /// If there is more than one possibility, it chooses the preferred one based
    /// on the following preference function that determine the sub-menu from which
    /// the root menu is extracted:
    /// - favor the sub-menu linked to an action having a path as it probably indicates
    ///   a "major" action
    /// - then favor the sub-menu with the smallest menu id as it probably indicates
    ///   that it belongs to the main module of the model and not a sub-one.
    ///
    /// :param res_model: the model name for which we want to find the best
    ///     menu root id
    /// :return: the best menu root id, or none when not found
    pub async fn _get_best_backend_root_menu_id_for_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_model: String = p.get("res_model", String::new())?;
        p.done()?;
        // with contextlib.suppress(AccessError):  # if no access to the menu, return None
        match best_backend_root_menu_id_for_model(recs, &res_model).await {
            Ok(menu_root_id) => Ok(menu_root_id.map_or(Ret::None, |id| Ret::Value(v!(id)))),
            // `contextlib.suppress(AccessError)` swallows the access error only
            Err(err) if err.exception_type() == "AccessError" => Ok(Ret::None),
            Err(err) => Err(err),
        }
    }
}

/// The body of `_get_best_backend_root_menu_id_for_model`, without the
/// `contextlib.suppress(AccessError)` (the registered form applies it).
async fn best_backend_root_menu_id_for_model(recs: &Records, res_model: &str) -> OdooResult<Option<i64>> {
    // visible_menu_ids = self._visible_menu_ids()
    let visible_menu_ids = super::ret_value(
        recs.call("_visible_menu_ids", &[], &Object::new()).await?,
        "ir.ui.menu._visible_menu_ids",
    )?;
    let visible = |id: i64| visible_menu_ids.as_slice().map_or(false, |ids| ids.iter().any(|v| v.py_eq(&v!(id))));

    // Try first to get a menu root from the model implementation (take the less specialized i.e. the first one)
    let model = recs.env().try_model(res_model)?; // Python: `self.env[res_model]`
    let candidates = super::ret_value(
        model.call("_get_backend_root_menu_ids", &[], &Object::new()).await?,
        "_get_backend_root_menu_ids",
    )?;
    let menu_root_id = candidates
        .as_slice()
        .unwrap_or_default()
        .iter()
        .filter_map(|value| value.as_i64())
        .find(|m_id| visible(*m_id));
    if let Some(menu_root_id) = menu_root_id {
        return Ok(Some(menu_root_id));
    }

    // No menu root could be found by interrogating the model so fall back to a simple heuristic
    // Prefetch menu fields and all menu's actions of type act_window
    let menus = recs.model("ir.ui.menu").browse(super::ids_of_value(&visible_menu_ids));
    let rows = menus.read(Some(&["action", "parent_path"]), "_classic_read").await?;
    let act_window_ids: Vec<i64> = rows
        .iter()
        .filter_map(|menu| {
            // menu['action'] is a reference value: `ir.actions.act_window,<id>`
            let action = menu.get("action")?;
            let action = action.as_str()?;
            action.strip_prefix("ir.actions.act_window,").and_then(|suffix| suffix.trim().parse().ok())
        })
        .collect();
    // the result of the `filtered` is only used to prefetch the actions
    let _actions = recs
        .model("ir.actions.act_window")
        .sudo(true)
        .browse(act_window_ids.into_iter().map(Id::Db).collect::<Vec<_>>())
        .filtered_field("res_model")
        .await?;

    // menu_sudo = max(..., key=_menu_sort_key, default=(None, None))[0]
    //   if action and action.type == 'ir.actions.act_window' and action.res_model == res_model
    //      and all(int(menu_id) in visible_menu_ids for menu_id in menu.parent_path.split('/') if menu_id)
    //   key = (1 if action.path else 0, -menu.id)
    let mut best: Option<(i64, i64, i64)> = None; // (key_has_path, key_neg_id, menu_id)
    for menu in menus.sudo(true).iter() {
        // `for action in (menu.action,)` — the single action of the menu
        let action = menu.recs("action").await?;
        if action.is_empty() || action.model_name() != "ir.actions.act_window" {
            continue;
        }
        let action_res_model = action.get("res_model").await?;
        if action_res_model.as_str() != Some(res_model) {
            continue;
        }
        let parent_path = menu.get("parent_path").await?;
        let Some(parent_path) = parent_path.as_str() else {
            continue;
        };
        let all_visible = parent_path
            .split('/')
            .filter(|menu_id| !menu_id.is_empty())
            .all(|menu_id| menu_id.parse::<i64>().map(|id| visible(id)).unwrap_or(false));
        if !all_visible {
            continue;
        }
        let menu_id = menu.id()?.as_i64().unwrap_or(0);
        let has_path = action.get("path").await?.is_truthy();
        let key = (i64::from(has_path), -menu_id);
        if best.map_or(true, |current| key > (current.0, current.1)) {
            best = Some((key.0, key.1, menu_id));
        }
    }

    // return int(menu_sudo.parent_path[:menu_sudo.parent_path.index('/')]) if menu_sudo else None
    let Some((_, _, menu_id)) = best else {
        return Ok(None);
    };
    let menu_sudo = menus.sudo(true).browse(vec![Id::Db(menu_id)]);
    let parent_path = menu_sudo.get("parent_path").await?;
    let Some(parent_path) = parent_path.as_str() else {
        return Ok(None);
    };
    let Some((root, _)) = parent_path.split_once('/') else {
        return Ok(None);
    };
    root.parse::<i64>().map(Some).map_err(|err| OdooError::internal(format!("int({root:?}): {err}")))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = IrUiMenu;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.ui.menu".to_string()]);
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = IrUiMenu.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_get_best_backend_root_menu_id_for_model"]);
        // @api.model
        assert!(methods[0].flags.model);
    }
}
