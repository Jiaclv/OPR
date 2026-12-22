//! Port of `odoo/addons/account/models/account_full_reconcile.py`
//! (unit account-mdl-account_document_import_mixin).

use odoo::prelude::*;
use odoo::sql_db::{Cursor, mogrify};
use odoo_orm::method; // the method! macro (crate-root #[macro_export])
use odoo_orm::prelude::*;

/// `account.full.reconcile` (a `models.Model`): the full reconciliation of
/// journal items.
pub struct AccountFullReconcile;

impl ModelDef for AccountFullReconcile {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.full.reconcile").description("Full Reconcile")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::one2many("partial_reconcile_ids", "account.partial.reconcile", "full_reconcile_id")
                .string("Reconciliation Parts"),
            FieldDef::one2many("reconciled_line_ids", "account.move.line", "full_reconcile_id")
                .string("Matched Journal Items"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("create", create).create_multi(),
            Method::new("unlink", unlink),
        ]
    }
}

/// `cr.execute_values(sql.SQL(template), rows, page_size)` — the psycopg2
/// `extras.execute_values`: the rows render as `VALUES` tuples, executed in
/// chunks of ``page_size`` rows.
async fn execute_values(cr: &Cursor, template: &str, rows: &[Value], page_size: usize) -> OdooResult<()> {
    for chunk in rows.chunks(page_size.max(1)) {
        let values = chunk
            .iter()
            .map(|row| mogrify("%s", std::slice::from_ref(row)))
            .collect::<OdooResult<Vec<_>>>()?
            .join(",");
        cr.execute_raw(template.replacen("%s", &values, 1)).await?;
    }
    Ok(())
}

/// `def get_ids(commands)` (account_full_reconcile.py:16): the ids of a
/// one2many command list — the ids of the `LINK` commands and the id lists of
/// the `SET` commands.
fn get_ids(commands: &Value) -> OdooResult<Vec<i64>> {
    let Some(items) = commands.as_slice() else {
        return Err(OdooError::internal(format!(
            "'{}' object is not iterable",
            commands.type_name()
        )));
    };
    let mut ids = Vec::with_capacity(items.len());
    for command in items {
        let Some(parts) = command.as_slice() else {
            return Err(OdooError::internal(format!("Unexpected command: {}", command.py_repr())));
        };
        let code = parts
            .first()
            .and_then(Value::to_i64)
            .ok_or_else(|| OdooError::internal(format!("Unexpected command: {}", command.py_repr())))?;
        match code {
            // Command.LINK
            4 => {
                let Some(id) = parts.get(1).and_then(Value::to_i64) else {
                    return Err(OdooError::internal(format!("Unexpected command: {}", command.py_repr())));
                };
                ids.push(id);
            }
            // Command.SET
            6 => {
                let Some(set_ids) = parts.get(2).and_then(Value::to_ids) else {
                    return Err(OdooError::internal(format!("Unexpected command: {}", command.py_repr())));
                };
                ids.extend(set_ids);
            }
            _ => return Err(OdooError::internal(format!("Unexpected command: {}", command.py_repr()))),
        }
    }
    Ok(ids)
}

method! {
    /// `create(self, vals_list)` (account_full_reconcile.py:15): the o2m
    /// command lists are popped before the super() call and the move lines
    /// and partial reconciles are linked with a raw UPDATE, faster than
    /// writing every line.
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p
            .opt("vals_list")?
            .ok_or_else(|| OdooError::internal("create() missing 1 required positional argument: 'vals_list'"))?;
        p.done()?;
        // @api.model_create_multi: a single dict of values is accepted too.
        let vals_items: Vec<Value> = match vals_list {
            Value::Array(items) => items,
            vals_list @ Value::Object(_) => vec![vals_list],
            other => {
                return Err(OdooError::internal(format!(
                    "create() expects a list of dicts, got {}",
                    other.type_name()
                )));
            }
        };
        // Python: `vals.pop('reconciled_line_ids')` and
        // `vals.pop('partial_reconcile_ids')` — a KeyError when absent. The
        // pops mutate the values, so the super() call must receive the
        // cleaned dicts.
        let mut move_line_ids_per_vals = Vec::with_capacity(vals_items.len());
        let mut partial_ids_per_vals = Vec::with_capacity(vals_items.len());
        let mut cleaned_vals_list = Vec::with_capacity(vals_items.len());
        for vals in &vals_items {
            let mut vals_object = Object::from_value(vals)?;
            let reconciled_line_ids = vals_object
                .shift_remove("reconciled_line_ids")
                .ok_or_else(|| OdooError::internal("KeyError: 'reconciled_line_ids'"))?;
            move_line_ids_per_vals.push(get_ids(&reconciled_line_ids)?);
            let partial_reconcile_ids = vals_object
                .shift_remove("partial_reconcile_ids")
                .ok_or_else(|| OdooError::internal("KeyError: 'partial_reconcile_ids'"))?;
            partial_ids_per_vals.push(get_ids(&partial_reconcile_ids)?);
            cleaned_vals_list.push(Value::Object(vals_object));
        }

        // fulls = super().create(vals_list)
        let fulls = match cx.call_super(recs, &[Value::from_vec(cleaned_vals_list)], kwargs).await? {
            Ret::Records(fulls) => fulls,
            _ => return Err(OdooError::internal("create() did not return a recordset")),
        };

        recs.model("account.move.line").invalidate_model(Some(&["full_reconcile_id"]), true).await?;
        fulls.invalidate_recordset(Some(&["reconciled_line_ids"]), false).await?;
        let rows: OdooResult<Vec<Value>> = fulls
            .iter()
            .zip(move_line_ids_per_vals.iter())
            .map(|(full, line_ids)| {
                let full_id = full
                    .id()?
                    .as_i64()
                    .ok_or_else(|| OdooError::internal("a full reconcile was not saved yet"))?;
                Ok(Value::Tuple(vec![Value::Int(full_id), Value::from_vec(line_ids.clone())]))
            })
            .collect();
        execute_values(
            recs.env().cr(),
            "UPDATE account_move_line line
               SET full_reconcile_id = source.full_id
              FROM (VALUES %s) AS source(full_id, line_ids)
             WHERE line.id = ANY(source.line_ids)",
            &rows?,
            1000,
        )
        .await?;

        recs.model("account.partial.reconcile").invalidate_model(Some(&["full_reconcile_id"]), true).await?;
        fulls.invalidate_recordset(Some(&["partial_reconcile_ids"]), false).await?;
        let rows: OdooResult<Vec<Value>> = fulls
            .iter()
            .zip(partial_ids_per_vals.iter())
            .map(|(full, partial_ids)| {
                let full_id = full
                    .id()?
                    .as_i64()
                    .ok_or_else(|| OdooError::internal("a full reconcile was not saved yet"))?;
                Ok(Value::Tuple(vec![Value::Int(full_id), Value::from_vec(partial_ids.clone())]))
            })
            .collect();
        execute_values(
            recs.env().cr(),
            "UPDATE account_partial_reconcile partial
               SET full_reconcile_id = source.full_id
              FROM (VALUES %s) AS source(full_id, partial_ids)
             WHERE partial.id = ANY(source.partial_ids)",
            &rows?,
            1000,
        )
        .await?;

        // Python: self.env['account.partial.reconcile']._update_matching_number(fulls.reconciled_line_ids)
        let reconciled_line_ids = fulls.recs("reconciled_line_ids").await?;
        recs.model("account.partial.reconcile")
            .call("_update_matching_number", &[ids_value(&reconciled_line_ids)?], &Object::new())
            .await?;
        Ok(Ret::Records(fulls))
    }
}

method! {
    /// `unlink(self)` (account_full_reconcile.py:49): the default
    /// `ondelete='set null'` on `account_move_line.full_reconcile_id` nulls
    /// the FK in PostgreSQL when the full reconcile is removed, but
    /// `account_move_line.matching_number` is a plain Char that nobody
    /// recomputes. Mirror the contract of `create()` on the unlink path so
    /// each previously-linked line ends up with the correct value (False, or
    /// 'P<n>' when partial reconciles survive as zombies).
    async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let amls = recs.recs("reconciled_line_ids").await?;
        cx.call_super(recs, args, kwargs).await?;
        let amls = amls.exists().await?;
        if !amls.is_empty() {
            recs.model("account.partial.reconcile")
                .call("_update_matching_number", &[ids_value(&amls)?], &Object::new())
                .await?;
        }
        Ok(Ret::None)
    }
}

/// A recordset as the `Value` a dynamic call carries (contract §14): its
/// ids, `False` when empty, like a falsy Python recordset.
fn ids_value(recs: &Records) -> OdooResult<Value> {
    if recs.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(recs.int_ids()?))
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_ids_extracts_link_and_set_ids() {
        // [(4, 7), (6, False, [1, 2])]
        let commands = Value::from_vec(vec![
            Value::Tuple(vec![Value::Int(4), Value::Int(7)]),
            Value::Tuple(vec![Value::Int(6), Value::Bool(false), Value::from_vec(vec![1, 2])]),
        ]);
        assert_eq!(get_ids(&commands).unwrap(), vec![7, 1, 2]);
        // an empty command list
        assert!(get_ids(&Value::Array(Vec::new())).unwrap().is_empty());
    }

    #[test]
    fn test_get_ids_rejects_other_commands() {
        // Command.CREATE (0, {values}) is not accepted
        let command = Value::Tuple(vec![Value::Int(0), Value::Object(vals! {"name": "x"})]);
        let commands = Value::from_vec(vec![command.clone()]);
        assert_eq!(
            get_ids(&commands).unwrap_err().to_string(),
            format!("Unexpected command: {}", command.py_repr()),
        );
        // not a list of commands
        assert_eq!(get_ids(&Value::Int(42)).unwrap_err().to_string(), "'int' object is not iterable");
    }
}
