//! Port of `odoo/addons/mail/wizard/base_partner_merge_automatic_wizard.py`
//! (unit mail-wiz-base_module_uninstall): `BasePartnerMergeAutomaticWizard`,
//! the extension of `base.partner.merge.automatic.wizard` (the base addon's
//! merge wizard, unit base-partner-merge) that logs the merge on the
//! destination thread and clears it from the client store.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `class BasePartnerMergeAutomaticWizard(models.TransientModel)`
/// (base_partner_merge_automatic_wizard.py:8): `_inherit =
/// 'base.partner.merge.automatic.wizard'` — a pure extension of the base
/// addon's merge wizard (the class flags of an extension come from the
/// defining definition, so no `.transient()` here).
pub struct BasePartnerMergeAutomaticWizard;

impl ModelDef for BasePartnerMergeAutomaticWizard {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["base.partner.merge.automatic.wizard"]) // _inherit, no _name
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_log_merge_operation", _log_merge_operation),
            Method::new("_action_next_screen", _action_next_screen),
        ]
    }
}

method! {
    /// `_log_merge_operation(self, src_partners, dst_partner)`
    /// (base_partner_merge_automatic_wizard.py:11): log the merge operation on
    /// the destination partner. The partner recordsets travel as ids through
    /// the dynamic calls (contract §13; the base implementation binds the same
    /// shapes — see unit base-partner-merge).
    pub async fn _log_merge_operation(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let src_ids: Vec<i64> = p.opt("src_partners")?
            .ok_or_else(|| OdooError::internal("_log_merge_operation() missing 1 required positional argument: 'src_partners'"))?;
        let dst_id: i64 = p.opt("dst_partner")?
            .ok_or_else(|| OdooError::internal("_log_merge_operation() missing 1 required positional argument: 'dst_partner'"))?;
        p.done()?;
        // super()._log_merge_operation(src_partners, dst_partner)
        cx.call_super(recs, args, kwargs).await?;
        let dst_partner = recs.model("res.partner").browse(vec![Id::Db(dst_id)]);
        let src_partners = recs
            .model("res.partner")
            .browse(src_ids.into_iter().map(Id::Db).collect::<Vec<_>>());
        // dst_partner.message_post(body=self.env._(
        //     "Merged with the following partners: %s",
        //     [self.env._("%(partner)s <%(email)s> (ID %(id)s)", partner=p.name,
        //      email=p.email or "n/a", id=p.id) for p in src_partners],
        // ))
        let mut descriptions = Vec::with_capacity(src_partners.len());
        for partner in src_partners.iter() {
            let name = partner.get("name").await?;
            let email = partner.get("email").await?;
            // Python: `p.email or "n/a"`
            let email = if email.is_truthy() { email.to_string() } else { "n/a".to_string() };
            // Python: `%(partner)s <%(email)s> (ID %(id)s)` — `id` is an int
            descriptions.push(Value::from(format!(
                "{} <{}> (ID {})",
                name,
                email,
                partner.id()?.as_i64().unwrap_or_default(),
            )));
        }
        dst_partner
            .call(
                "message_post",
                &[],
                // Python: `"Merged with the following partners: %s" % [descriptions]` —
                // the list is formatted with its Python repr
                &vals! {"body": Value::from(format!(
                    "Merged with the following partners: {}",
                    Value::from_vec(descriptions).py_repr(),
                ))},
            )
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_action_next_screen(self)` (base_partner_merge_automatic_wizard.py:23):
    /// clear all partner threads from the client store then proceed as in
    /// super.
    ///
    /// Clearing the destination record ensures the messages are fetched again.
    /// As the thread may otherwise keep previously cached values.
    ///
    /// Other threads were actually deleted so they should be cleared either way.
    pub async fn _action_next_screen(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // action = super()._action_next_screen()
        let _action = cx.call_super(recs, args, kwargs).await?;
        // return Store().delete(self.partner_ids | self.dst_partner_id,
        //     as_thread=True).get_client_action(next_action=action)
        todo!(
            "TODO(port): base_partner_merge_automatic_wizard.py:32 uses mail.tools.discuss.Store (mail tools unit)"
        )
    }
}

/// The classes of this unit file, for `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(BasePartnerMergeAutomaticWizard)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = BasePartnerMergeAutomaticWizard;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["base.partner.merge.automatic.wizard".to_string()]);
        let methods = def.methods();
        assert_eq!(
            methods.iter().map(|m| m.name).collect::<Vec<_>>(),
            vec!["_log_merge_operation", "_action_next_screen"]
        );
    }

    /// The body of `_log_merge_operation`: the per-partner descriptions and the
    /// Python list repr they are joined into (no database involved — the
    /// formatting helpers are pure).
    #[test]
    fn test_merge_message_formatting() {
        let descriptions = vec![
            Value::from("A <a@x> (ID 1)"),
            Value::from("B <n/a> (ID 2)"),
        ];
        assert_eq!(
            Value::from_vec(descriptions).py_repr(),
            "['A <a@x> (ID 1)', 'B <n/a> (ID 2)']"
        );
        assert_eq!(
            format!("Merged with the following partners: {}", Value::from_vec(vec![Value::from("A <a@x> (ID 1)")]).py_repr()),
            "Merged with the following partners: ['A <a@x> (ID 1)']",
        );
    }
}
