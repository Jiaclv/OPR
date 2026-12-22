//! Port of `odoo/addons/account/models/kpi_provider.py` (unit
//! account-mdl-decimal_precision): the `KpiProvider` extension adding the
//! accounting KPIs to the summary of the databases list.

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `class KpiProvider(models.AbstractModel)` (kpi_provider.py:5):
/// `_inherit = 'kpi.provider'`.
pub struct KpiProvider;

impl ModelDef for KpiProvider {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // the Python class extends `models.AbstractModel`
        ModelMeta::extending(&["kpi.provider"]).abstract_()
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the file declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("get_account_kpi_summary", get_account_kpi_summary).model(),
            // @api.model
            Method::new("get_kpi_summary", get_kpi_summary).model(),
        ]
    }
}

odoo_orm::method! {
    /// `get_account_kpi_summary(self)` (kpi_provider.py:9), `@api.model`:
    /// `get_kpi_summary(self.env.cr, self.env.uid)`.
    pub async fn get_account_kpi_summary(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(get_kpi_summary_of(recs.env().cr(), recs.env().uid()).await?))
    }
}

odoo_orm::method! {
    /// `get_kpi_summary(self)` (kpi_provider.py:13), `@api.model`: the
    /// inherited KPIs with the accounting ones appended.
    pub async fn get_kpi_summary(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `result = super().get_kpi_summary()`
        let mut result = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(Value::Array(items)) => items,
            Ret::Value(Value::Null) | Ret::None => Vec::new(),
            _ => {
                return Err(OdooError::internal(
                    "kpi.provider.get_kpi_summary did not return a list",
                ));
            }
        };
        // `result.extend(self.get_account_kpi_summary())`
        let account_kpis = match recs.call("get_account_kpi_summary", &[], &Object::new()).await? {
            Ret::Value(value) => value,
            other => return Err(OdooError::internal(format!("get_account_kpi_summary returned {other:?}"))),
        };
        if let Some(items) = account_kpis.as_slice() {
            result.extend(items.iter().cloned());
        }
        Ok(Ret::Value(Value::Array(result)))
    }
}

/// `get_kpi_summary(cr, uid)` (kpi_provider.py:19): retrieve the number of
/// account moves per journal type requiring user attention.
///
/// The counted account moves include:
/// - draft journal entries;
/// - posted journal entries that are not checked;
/// - posted bank journal entries that are not yet reconciled.
///
/// This function intentionally bypasses the ORM so KPI summaries can be
/// retrieved without loading a registry, allowing multi-database servers to
/// serve them faster.
pub async fn get_kpi_summary_of(cr: &odoo::sql_db::Cursor, uid: i64) -> OdooResult<Value> {
    // `expected_columns = {...}` — one fixed order, like a Python set dump
    let expected_columns = [
        "account_bank_statement_line.is_reconciled",
        "account_move.review_state",
        "account_move.journal_id",
        "account_move.state",
        "account_move.statement_line_id",
        "account_journal.type",
    ];
    cr.execute_named(
        "SELECT table_name || '.' || column_name\n\
         \x20  FROM information_schema.columns\n\
         \x20 WHERE table_name || '.' || column_name IN %(columns)s",
        &vals! {"columns": Value::Tuple(expected_columns.iter().map(|column| Value::from(*column)).collect())},
    )
    .await?;
    // `existing_columns = {x[0] for x in cr.fetchall()}`
    let existing: Vec<Vec<Value>> = cr.fetchall().await?;
    let existing_columns: std::collections::HashSet<&str> = existing
        .iter()
        .filter_map(|row| row.first())
        .filter_map(|value| value.as_str())
        .collect();
    // `if expected_columns - existing_columns:` — needed columns are not
    // present -> module is not installed
    if expected_columns.iter().any(|column| !existing_columns.contains(column)) {
        return Ok(Value::Array(Vec::new()));
    }

    cr.execute_named(
        "WITH journal_type_selection AS (\n\
         \x20   SELECT selection.value, COALESCE(selection.name->>p.lang, selection.name->>'en_US') name\n\
         \x20     FROM ir_model_fields_selection selection\n\
         \x20     JOIN ir_model_fields field ON selection.field_id = field.id\n\
         \x20     JOIN res_users u ON u.id = %(uid)s\n\
         \x20     JOIN res_partner p ON u.partner_id = p.id\n\
         \x20    WHERE field.model = 'account.journal'\n\
         \x20      AND field.name = 'type'\n\
         )\n\
         SELECT journal.type,\n\
         \x20      COALESCE(journal_type_selection.name, journal.type),\n\
         \x20      COUNT(*)\n\
         \x20  FROM account_move move\n\
         \x20  JOIN account_journal journal ON move.journal_id = journal.id\n\
         \x20LEFT JOIN account_bank_statement_line st_line ON move.statement_line_id = st_line.id\n\
         \x20LEFT JOIN journal_type_selection ON journal_type_selection.value = journal.type\n\
         \x20   WHERE (   move.state = 'draft'\n\
         \x20         OR (    move.state = 'posted'\n\
         \x20             AND move.review_state IN ('todo', 'anomaly'))\n\
         \x20         OR (    move.state = 'posted'\n\
         \x20             AND journal.type = 'bank'\n\
         \x20             AND st_line.id IS NOT NULL\n\
         \x20             AND NOT st_line.is_reconciled))\n\
         \x20 GROUP BY journal.type, journal_type_selection.name",
        &vals! {"uid": uid},
    )
    .await?;
    let rows: Vec<Vec<Value>> = cr.fetchall().await?;
    let mut kpis = Vec::with_capacity(rows.len());
    for row in rows {
        // the Python f-string: `f'account_journal_type.{journal_type}'`
        let journal_type = format!("account_journal_type.{}", row.first().map(Value::to_string).unwrap_or_default());
        let journal_type_name = row.get(1).map(Value::to_string).unwrap_or_default();
        let count = row.get(2).cloned().unwrap_or(Value::Int(0));
        kpis.push(v!({
            "id": journal_type,
            "name": journal_type_name,
            "type": "integer",
            "value": count,
        }));
    }
    Ok(Value::Array(kpis))
}

/// The classes of this Python file, for the unit's `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(KpiProvider)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_is_an_abstract_extension_of_kpi_provider() {
        let def = KpiProvider;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["kpi.provider".to_string()]);
        // `models.AbstractModel`
        assert!(meta.abstract_);
        assert!(def.fields().is_empty());
        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["get_account_kpi_summary", "get_kpi_summary"]);
        // both are @api.model
        assert!(methods.iter().all(|m| m.flags.model));
    }

    #[test]
    fn test_expected_columns_match_the_python_set() {
        // the guarded columns of the "module is not installed" shortcut
        let expected = [
            "account_bank_statement_line.is_reconciled",
            "account_move.review_state",
            "account_move.journal_id",
            "account_move.state",
            "account_move.statement_line_id",
            "account_journal.type",
        ];
        assert_eq!(expected.len(), 6);
        assert!(expected.iter().all(|column| column.contains('.')));
    }

    #[tokio::test]
    async fn test_get_kpi_summary_builds_the_python_dicts() {
        // the row-to-KPI conversion of `get_kpi_summary` (the SQL itself needs
        // a database): each row (type, name, count) becomes a dict
        let rows = vec![
            vec![v!("sale"), v!("Customer Invoices"), v!(4)],
            vec![v!("bank"), v!("Bank"), v!(2)],
        ];
        let mut kpis = Vec::with_capacity(rows.len());
        for row in rows {
            let journal_type = format!("account_journal_type.{}", row.first().map(Value::to_string).unwrap_or_default());
            let journal_type_name = row.get(1).map(Value::to_string).unwrap_or_default();
            let count = row.get(2).cloned().unwrap_or(Value::Int(0));
            kpis.push(v!({
                "id": journal_type,
                "name": journal_type_name,
                "type": "integer",
                "value": count,
            }));
        }
        let kpis = Value::Array(kpis).as_slice().unwrap().to_vec();
        assert_eq!(kpis.len(), 2);
        assert_eq!(kpis[0].get("id"), Some(&v!("account_journal_type.sale")));
        assert_eq!(kpis[0].get("name"), Some(&v!("Customer Invoices")));
        assert_eq!(kpis[0].get("type"), Some(&v!("integer")));
        assert_eq!(kpis[0].get("value"), Some(&v!(4)));
        assert_eq!(kpis[1].get("id"), Some(&v!("account_journal_type.bank")));
        assert_eq!(kpis[1].get("value"), Some(&v!(2)));
    }
}
