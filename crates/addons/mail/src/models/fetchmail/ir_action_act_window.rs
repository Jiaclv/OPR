//! Port of `odoo/addons/mail/models/ir_action_act_window.py` (unit
//! mail-mdl-fetchmail): the `ir.actions.act_window.view` extension adding the
//! `activity` view mode.

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldArgs, FieldDef, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `class IrActionsAct_WindowView(models.Model)` (ir_action_act_window.py:5):
/// a pure extension of `ir.actions.act_window.view`.
pub struct IrActionsActWindowView;

impl ModelDef for IrActionsActWindowView {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.actions.act_window.view"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![view_mode()]
    }

    fn methods(&self) -> Vec<Method> {
        Vec::new()
    }
}

/// `view_mode = fields.Selection(selection_add=[('activity', 'Activity')],
/// ondelete={'activity': 'cascade'})`: the extension only adds the new
/// option; the port leaves the inherited `selection` slot unset so the merge
/// keeps the base one.
fn view_mode() -> FieldDef {
    let mut field = FieldDef::selection("view_mode", SelectionSpec::Static(Vec::new()));
    field.args = FieldArgs::Selection {
        selection: None,
        selection_add: Some(vec![("activity".to_string(), Some("Activity".to_string()))]),
        order_by_key: None,
        validate: None,
        ondelete: Some(vec![("activity".to_string(), "cascade".to_string())]),
    };
    field
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_view_mode_selection_add() {
        let meta = IrActionsActWindowView.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.actions.act_window.view".to_string()]);
        let field = IrActionsActWindowView.fields().remove(0);
        assert_eq!(field.name, "view_mode");
        match &field.args {
            FieldArgs::Selection { selection, selection_add, ondelete, .. } => {
                // the inherited selection stays unset: the merge keeps it
                assert!(selection.is_none());
                assert_eq!(
                    selection_add.as_ref().unwrap(),
                    &vec![("activity".to_string(), Some("Activity".to_string()))]
                );
                assert_eq!(
                    ondelete.as_ref().unwrap(),
                    &vec![("activity".to_string(), "cascade".to_string())]
                );
            }
            _ => panic!("view_mode is a selection"),
        }
    }
}
