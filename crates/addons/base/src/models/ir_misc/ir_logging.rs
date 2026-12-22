//! Port of `odoo/addons/base/models/ir_logging.py` (unit base-ir-misc).

#[allow(unused_imports)] // the file convention: start with the odoo prelude
use odoo::prelude::*;
use odoo_orm::method; // the method! macro (crate-root #[macro_export])
use odoo_orm::prelude::*;

/// `ir.logging` (a `models.Model`): the log records sent to the database by
/// the `--log-db` option.
pub struct IrLogging;

impl ModelDef for IrLogging {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.logging")
            .description("Logging")
            .order("id DESC")
            .allow_sudo_commands(false) // _allow_sudo_commands
    }

    fn fields(&self) -> Vec<FieldDef> {
        // The _log_access fields are defined manually for the following
        // reasons:
        //
        // - The entries in ir_logging are filled in with sql queries bypassing
        //   the orm. As the --log-db cli option allows to insert ir_logging
        //   entries into a remote database, the one2many *_uid fields make no
        //   sense in the first place but we will keep it for backward
        //   compatibility.
        //
        // - Also, when an ir_logging entry is triggered by the orm (when using
        //   --log-db) at the moment it is making changes to the res.users
        //   model, the ALTER TABLE will aquire an exclusive lock on res_users,
        //   preventing the ir_logging INSERT to be processed, hence the
        //   ongoing module install/update will hang forever as the orm is
        //   blocked by the ir_logging query that will never occur.
        vec![
            FieldDef::integer("create_uid").string("Created by").readonly(true),
            FieldDef::datetime("create_date").string("Created on").readonly(true),
            FieldDef::integer("write_uid").string("Last Updated by").readonly(true),
            FieldDef::datetime("write_date").string("Last Updated on").readonly(true),
            FieldDef::char("name").required(true),
            FieldDef::selection(
                "type",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("client".into(), "Client".into()),
                    ("server".into(), "Server".into()),
                ]),
            )
            .required(true)
            .index(true),
            FieldDef::char("dbname").string("Database Name").index(true),
            FieldDef::char("level").index(true),
            FieldDef::text("message").required(true),
            FieldDef::char("path").required(true),
            FieldDef::char("func").string("Function").required(true),
            FieldDef::char("line").required(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("init", init)]
    }
}

method! {
    /// `init(self)` (ir_logging.py:36): drop the `write_uid` foreign key the
    /// ORM used to create on the table (the entries bypass the orm; see the
    /// field comments).
    async fn init(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        cx.call_super(recs, args, kwargs).await?;
        recs.env()
            .cr()
            .execute(
                "select 1 from information_schema.constraint_column_usage \
                 where table_name = 'ir_logging' and constraint_name = 'ir_logging_write_uid_fkey' \
                 and table_schema = current_schema",
                &[],
            )
            .await?;
        if recs.env().cr().rowcount().await > 0 {
            // DROP CONSTRAINT unconditionally takes an ACCESS EXCLUSIVE lock
            // on the table, even "IF EXISTS" is set and not matching; disabling
            // the relevant trigger instead acquires SHARE ROW EXCLUSIVE, which
            // still conflicts with the ROW EXCLUSIVE needed for an insert
            recs.env()
                .cr()
                .execute("ALTER TABLE ir_logging DROP CONSTRAINT ir_logging_write_uid_fkey", &[])
                .await?;
        }
        Ok(Ret::None)
    }
}
