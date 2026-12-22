//! Port of `odoo/addons/base/models/res_users.py` lines 144-162 --
//! `ResUsersLog` (`res.users.log`).

#[allow(unused_imports)]
use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

/// `class ResUsersLog(models.Model)` (res_users.py:144).
pub struct ResUsersLog;

impl ModelDef for ResUsersLog {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.users.log")
            .order("id desc")
            .description("Users Log")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // Uses the magical fields `create_uid` and `create_date` for
            // recording logins. See `mail.presence` for more recent activity
            // tracking purposes.
            //
            // create_uid = fields.Many2one('res.users', string='Created by',
            //     readonly=True, index=True)
            FieldDef::many2one("create_uid", "res.users")
                .string("Created by")
                .readonly(true)
                .index(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_gc_user_logs", _gc_user_logs).autovacuum(true)]
    }
}

method! {
    /// `_gc_user_logs()` (res_users.py:154): delete the login log entries
    /// that are not the most recent one of their user.
    pub(super) async fn _gc_user_logs(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let cr = recs.env().cr();
        cr.execute(
            r#"
            DELETE FROM res_users_log log1 WHERE EXISTS (
                SELECT 1 FROM res_users_log log2
                WHERE log1.create_uid = log2.create_uid
                AND log1.create_date < log2.create_date
            )
        "#,
            &[],
        )
        .await?;
        // _logger.info("GC'd %d user log entries", self.env.cr.rowcount)
        odoo::logging::Logger::new("odoo.addons.base.models.res_users")
            .info(format!("GC'd {} user log entries", cr.rowcount().await));
        Ok(Ret::None)
    }
}
