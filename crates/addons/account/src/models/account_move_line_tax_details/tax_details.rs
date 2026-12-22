//! Port of `odoo/addons/account/models/account_move_line_tax_details.py`
//! (unit account-mdl-account_move_line_tax_details): the `AccountMoveLine`
//! `_inherit` extension building the SQL of the tax-details sub-query.
//!
//! The Python methods return `odoo.tools.SQL` objects and take a `Query`
//! (`orm/query.py`) as the `domain_query` argument; neither travels through a
//! dynamic call, so:
//! - the registered forms return the SQL as its `sql_tuple`
//!   `[code, [params...]]` (what `cr.execute` consumes);
//! - `_get_query_tax_details` takes the `domain_query` as a *query token*
//!   (`query.to_token()`, taken back with `Query::from_token` — Python passes
//!   the `Query` object itself, and the body reads its `from_clause` /
//!   `where_clause`).

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};
use odoo_orm::query::Query;
use odoo_orm::records::Records;
use odoo_tools::sql::{SqlArg, SQL};

use super::shared::ret_value;

/// Rebuild an `SQL` from its `sql_tuple` parts (the dynamic-call form): the
/// code already carries its `%s` placeholders, so re-formatting it with the
/// parameters as plain values keeps the code and re-appends the parameters in
/// order (a literal `%%` cannot appear in a stored SQL code, Python collapses
/// it at construction time like `SQL::new` does).
fn sql_from_parts(code: &str, params: Vec<Value>) -> OdooResult<SQL> {
    SQL::format(code, params.iter().map(|param| SqlArg::Value(param.clone())))
}

/// The SQL as the `Value` the registered forms return (its `sql_tuple`):
/// `[code, [params...]]`.
fn sql_return_value(sql: &SQL) -> Value {
    let (code, params) = sql.sql_tuple();
    Value::from_vec(vec![Value::from(code), Value::from_vec(params)])
}

/// Read back the `sql_tuple` `Value` of a dynamic-call result.
fn sql_of_return(ret: Ret, what: &str) -> OdooResult<SQL> {
    let value = ret_value(ret, what)?;
    let parts = value
        .as_slice()
        .filter(|parts| parts.len() == 2)
        .ok_or_else(|| OdooError::internal(format!("{what} did not return a [code, [params]] SQL pair")))?;
    let code = parts[0]
        .as_str()
        .ok_or_else(|| OdooError::internal(format!("{what} SQL code is not a string")))?;
    sql_from_parts(code, parts[1].as_slice().unwrap_or_default().to_vec())
}

// ---------------------------------------------------------------------------
// `_get_extra_query_base_tax_line_mapping` (account_move_line_tax_details.py:10).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_extra_query_base_tax_line_mapping(self)` (`@api.model`,
    /// account_move_line_tax_details.py:11) — TO OVERRIDE: extra SQL added to
    /// the ON clause joining the base lines to the tax lines. The base
    /// returns an empty `SQL()`.
    ///
    /// The registered form returns the SQL as its `sql_tuple`
    /// (`[code, [params]]`).
    pub async fn _get_extra_query_base_tax_line_mapping(
        _recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Ok(Ret::Value(sql_return_value(&SQL::new("")?)))
    }
}

// ---------------------------------------------------------------------------
// `_get_query_tax_details_aml_fields` (account_move_line_tax_details.py:15).
// ---------------------------------------------------------------------------

/// The field names of `_get_query_tax_details_aml_fields`
/// (account_move_line_tax_details.py:16), in order.
pub(crate) const QUERY_TAX_DETAILS_AML_FIELDS: [&str; 14] = [
    "id",
    "move_id",
    "currency_id",
    "company_currency_id",
    "partner_id",
    "tax_repartition_line_id",
    "group_tax_id",
    "tax_line_id",
    "balance",
    "amount_currency",
    "quantity",
    "display_type",
    "account_id",
    "analytic_distribution",
];

odoo_orm::method! {
    /// `_get_query_tax_details_aml_fields(self)` (`@api.model`,
    /// account_move_line_tax_details.py:16): the `account.move.line` fields
    /// the tax-details query selects, as a tuple.
    pub async fn _get_query_tax_details_aml_fields(
        _recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Tuple(
            QUERY_TAX_DETAILS_AML_FIELDS.iter().map(|field| Value::from(*field)).collect(),
        )))
    }
}

// ---------------------------------------------------------------------------
// `_get_query_tax_details` (account_move_line_tax_details.py:34).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_query_tax_details(self, domain_query, include_without_tax_line=False)`
    /// (`@api.model`, account_move_line_tax_details.py:35): build the
    /// tax-details SQL from the search query of the moves' lines.
    ///
    /// `domain_query` travels as a *query token* (`query.to_token()`, taken
    /// back with `Query::from_token` — Python passes the `Query` object);
    /// the returned SQL travels as its `sql_tuple`.
    pub async fn _get_query_tax_details(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain_query: Value = p.get("domain_query", Value::Bool(false))?;
        let include_without_tax_line: bool = p.get("include_without_tax_line", false)?;
        p.done()?;
        let domain_query = Query::from_token(&domain_query).ok_or_else(|| {
            OdooError::internal("domain_query must be a query token (query.to_token())")
        })?;
        let sql = get_query_tax_details_impl(recs, &domain_query, include_without_tax_line).await?;
        Ok(Ret::Value(sql_return_value(&sql)))
    }
}

/// The body of `_get_query_tax_details` (account_move_line_tax_details.py:35),
/// on the typed shapes: the built SQL, parameters included.
pub(crate) async fn get_query_tax_details_impl(
    recs: &Records,
    domain_query: &Query,
    include_without_tax_line: bool,
) -> OdooResult<SQL> {
    // extra_query_base_tax_line_mapping = self._get_extra_query_base_tax_line_mapping()
    // — a virtual call: the overrides of the other addons must be picked up.
    let extra_query_base_tax_line_mapping = sql_of_return(
        recs
            .call("_get_extra_query_base_tax_line_mapping", &[], &Object::new())
            .await?,
        "account.move.line._get_extra_query_base_tax_line_mapping",
    )?;
    // aml_fields = self._get_query_tax_details_aml_fields()
    let aml_fields_value = ret_value(
        recs.call("_get_query_tax_details_aml_fields", &[], &Object::new()).await?,
        "account.move.line._get_query_tax_details_aml_fields",
    )?;
    let aml_fields: Vec<String> = aml_fields_value
        .as_slice()
        .unwrap_or_default()
        .iter()
        .map(|field| field.to_string())
        .collect();
    let mut aml_field_sqls: Vec<SqlArg> = Vec::with_capacity(aml_fields.len());
    for field_name in &aml_fields {
        if field_name == "id" {
            aml_field_sqls.push(SqlArg::Sql(SQL::identifier_sub("aml", field_name)?));
        } else {
            // Python: SQL('ANY_VALUE(%(field)s) AS %(alias)s',
            //             field=SQL.identifier('aml', field_name),
            //             alias=SQL.identifier(field_name))
            aml_field_sqls.push(SqlArg::Sql(SQL::format(
                "ANY_VALUE(%s) AS %s",
                [
                    SqlArg::Sql(SQL::identifier_sub("aml", field_name)?),
                    SqlArg::Sql(SQL::identifier(field_name)?),
                ],
            )?));
        }
    }
    let aml_fields_select = SQL::new(",\n                    ")?.join(aml_field_sqls)?;
    // tax_line_join = SQL('LEFT JOIN') if include_without_tax_line else SQL('JOIN')
    let tax_line_join = if include_without_tax_line { SQL::new("LEFT JOIN")? } else { SQL::new("JOIN")? };

    // Python formats the query with the named arguments
    // (table_references=..., search_condition=..., aml_fields_select=...,
    // tax_line_join=..., extra_query_base_tax_line_mapping=...); the
    // placeholders appear in the text in this order:
    // table_references, search_condition, aml_fields_select, tax_line_join,
    // tax_line_join, aml_fields_select, tax_line_join,
    // extra_query_base_tax_line_mapping.
    SQL::format(
        r#"
            WITH filtered_aml AS MATERIALIZED (
                SELECT account_move_line.*
                FROM %s
                WHERE %s
            ),
            base_lines AS (
                SELECT
                    %s,
                    ARRAY_AGG(tax.id ORDER BY tax.sequence, tax.id) AS direct_tax_ids,
                    ARRAY_AGG(tax.id) FILTER (WHERE tax.amount_type = 'group') AS group_tax_ids,
                    ARRAY_AGG(COALESCE(child_tax.id, tax.id) ORDER BY tax.sequence, tax.id, child_tax.sequence, child_tax.id)
                        FILTER (
                            WHERE CASE
                                WHEN child_tax.id IS NULL
                                THEN tax.is_base_affected
                                ELSE child_tax.is_base_affected
                            END
                        ) AS applied_tax_ids
                FROM filtered_aml aml
                %s account_move_line_account_tax_rel rel ON aml.id = rel.account_move_line_id
                %s account_tax tax ON tax.id = rel.account_tax_id
                LEFT JOIN account_tax_filiation_rel tax_filiation ON tax_filiation.parent_tax = tax.id
                LEFT JOIN account_tax child_tax ON child_tax.id = tax_filiation.child_tax
                WHERE rel.account_tax_id IS NOT NULL OR (aml.display_type = 'product' AND aml.tax_repartition_line_id IS NULL)
                GROUP BY aml.id
            ),
            tax_lines AS (
                SELECT
                    %s,
                    ANY_VALUE(tax_rep.account_id) AS rep_account_id,
                    ANY_VALUE(tax_rep.factor_percent) AS factor_percent,
                    ANY_VALUE(tax_rep.use_in_tax_closing) AS use_in_tax_closing,
                    ANY_VALUE(COALESCE(aml.group_tax_id, aml.tax_line_id)) AS applied_tax_id,
                    COALESCE(
                        ARRAY_AGG(rel.account_tax_id ORDER BY tax.sequence, tax.id) FILTER (WHERE rel.account_tax_id IS NOT NULL),
                        ARRAY[]::integer[]
                    ) AS applied_tax_ids
                FROM filtered_aml aml
                JOIN account_tax_repartition_line tax_rep ON tax_rep.id = aml.tax_repartition_line_id
                JOIN account_tax line_tax ON line_tax.id = aml.tax_line_id
                LEFT JOIN account_move_line_account_tax_rel rel ON aml.id = rel.account_move_line_id
                LEFT JOIN account_tax tax ON tax.id = rel.account_tax_id
                GROUP BY aml.id
            ),
            tax_data AS (
                SELECT
                    tax_line.id AS tax_line_id,
                    tax_line.balance AS tax_amount,
                    tax_line.amount_currency AS tax_amount_currency,
                    base_line.id AS base_line_id,
                    base_line.move_id,
                    tax_line.display_type,
                    tax_line.tax_line_id AS tax_id,
                    tax_line.group_tax_id,
                    tax_line.tax_repartition_line_id,
                    base_line.account_id AS base_account_id,
                    tax.sequence,
                    CASE WHEN tax.amount_type = 'fixed' THEN base_line.quantity ELSE base_line.balance END AS base_value,
                    base_line.balance AS base_amount,
                    CASE WHEN tax.amount_type = 'fixed' THEN base_line.quantity ELSE base_line.amount_currency END AS base_value_currency,
                    base_line.amount_currency AS base_amount_currency,
                    curr.decimal_places AS curr_prec,
                    comp_curr.decimal_places AS comp_curr_prec,
                    (
                        tax.tax_exigibility != 'on_payment'
                        OR move.tax_cash_basis_rec_id IS NOT NULL
                        OR move.always_tax_exigible
                    ) AS tax_exigible
                FROM base_lines base_line
                JOIN account_move move ON move.id = base_line.move_id
                JOIN res_currency curr ON curr.id = base_line.currency_id
                JOIN res_currency comp_curr ON comp_curr.id = base_line.company_currency_id
                %s (
                    tax_lines tax_line
                    JOIN account_tax tax ON tax_line.tax_line_id = tax.id
                )
                ON tax_line.move_id = base_line.move_id
                AND tax_line.currency_id = base_line.currency_id
                AND tax_line.partner_id IS NOT DISTINCT FROM base_line.partner_id
                AND (
                    (
                        base_line.tax_repartition_line_id IS NULL
                        AND tax_line.applied_tax_id = ANY(base_line.direct_tax_ids)
                    )
                    OR (
                        base_line.tax_repartition_line_id IS NOT NULL
                        AND tax_line.tax_line_id = ANY(base_line.direct_tax_ids)
                        AND (
                            tax_line.group_tax_id = base_line.group_tax_id
                            OR (
                                NOT EXISTS (
                                    SELECT 1
                                    FROM account_tax_filiation_rel tax_filiation
                                    WHERE tax_filiation.parent_tax = tax_line.group_tax_id
                                    AND tax_filiation.child_tax = tax_line.tax_line_id
                                )
                                AND NOT EXISTS (
                                    SELECT 1
                                    FROM account_tax_filiation_rel tax_filiation
                                    WHERE tax_filiation.parent_tax = base_line.group_tax_id
                                    AND tax_filiation.child_tax = tax_line.tax_line_id
                                )
                            )
                        )
                    )
                ) AND (
                        move.move_type != 'entry'
                    OR (tax.tax_exigibility = 'on_payment' AND tax.cash_basis_transition_account_id IS NOT NULL)
                    OR sign(base_line.balance) = sign(tax_line.balance * tax.amount * tax_line.factor_percent)
                ) AND (
                    NOT tax.include_base_amount
                    OR NOT tax.is_base_affected
                    OR base_line.applied_tax_ids[
                        ARRAY_LENGTH(base_line.applied_tax_ids, 1) - CARDINALITY(tax_line.applied_tax_ids):ARRAY_LENGTH(base_line.applied_tax_ids, 1)
                    ] = ARRAY[tax_line.tax_line_id] || tax_line.applied_tax_ids
                ) AND (
                    tax_line.rep_account_id IS NOT NULL
                    OR (
                        tax.tax_exigibility = 'on_payment'
                        AND tax.cash_basis_transition_account_id IS NOT NULL
                    )
                    OR base_line.account_id = tax_line.account_id
                ) AND (
                    (tax.analytic IS NOT TRUE AND tax_line.use_in_tax_closing IS TRUE)
                    OR base_line.analytic_distribution IS NOT DISTINCT FROM tax_line.analytic_distribution
                )
                %s
                WHERE tax_line.id IS NOT NULL OR base_line.tax_repartition_line_id IS NULL
            ),
            aggregated AS (
                SELECT
                    *,
                    SUM(base_value) OVER tax_partition_ordered AS base_cumul,
                    SUM(base_value) OVER tax_partition AS base,
                    SUM(base_value_currency) OVER tax_partition_ordered AS base_cumul_currency,
                    SUM(base_value_currency) OVER tax_partition AS base_currency
                FROM tax_data
                WINDOW
                    tax_partition AS (PARTITION BY tax_line_id, tax_id),
                    tax_partition_ordered AS (tax_partition ORDER BY sequence, base_line_id)
            )
            SELECT
                tax_line_id || '-' || base_line_id AS mapping_id,
                base_line_id,
                tax_line_id,
                display_type,
                tax_id,
                group_tax_id,
                tax_exigible,
                base_account_id,
                tax_repartition_line_id,
                base_amount,
                COALESCE(
                    ROUND(tax_amount * base_cumul / NULLIF(base, 0), comp_curr_prec)
                    - LAG(ROUND(tax_amount * base_cumul / NULLIF(base, 0), comp_curr_prec), 1, 0.0)
                        OVER tax_detail_partition,
                    0.0
                ) AS tax_amount,
                base_amount_currency,
                COALESCE(
                    ROUND(tax_amount_currency * base_cumul_currency / NULLIF(base_currency, 0), curr_prec)
                    - LAG(ROUND(tax_amount_currency * base_cumul_currency / NULLIF(base_currency, 0), curr_prec), 1, 0.0)
                        OVER tax_detail_partition,
                    0.0
                ) AS tax_amount_currency
            FROM aggregated
            WINDOW tax_detail_partition AS (PARTITION BY tax_line_id, tax_id ORDER BY tax_line_id, base_line_id)
            ORDER BY tax_line_id, base_line_id
            "#,
        [
            SqlArg::Sql(domain_query.from_clause()?.clone()),
            SqlArg::Sql(domain_query.where_clause()?.clone()),
            SqlArg::Sql(aml_fields_select.clone()),
            SqlArg::Sql(tax_line_join.clone()),
            SqlArg::Sql(tax_line_join.clone()),
            SqlArg::Sql(aml_fields_select),
            SqlArg::Sql(tax_line_join),
            SqlArg::Sql(extra_query_base_tax_line_mapping),
        ],
    )
}

// ---------------------------------------------------------------------------
// `_get_query_tax_details_from_domain` (account_move_line_tax_details.py:226).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_query_tax_details_from_domain(self, domain, include_without_tax_line=False)`
    /// (`@api.model`, account_move_line_tax_details.py:227): create the tax
    /// details sub-query based on the orm domain passed as parameter.
    ///
    /// The returned SQL travels as its `sql_tuple` (`[code, [params]]`).
    pub async fn _get_query_tax_details_from_domain(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let include_without_tax_line: bool = p.get("include_without_tax_line", false)?;
        p.done()?;
        let sql = get_query_tax_details_from_domain_impl(recs, &domain, include_without_tax_line).await?;
        Ok(Ret::Value(sql_return_value(&sql)))
    }
}

/// The body of `_get_query_tax_details_from_domain`
/// (account_move_line_tax_details.py:227), on the typed shapes.
pub(crate) async fn get_query_tax_details_from_domain_impl(
    recs: &Records,
    domain: &Value,
    include_without_tax_line: bool,
) -> OdooResult<SQL> {
    // Python: query = self.env['account.move.line']._search(domain)
    // (the default offset=0, limit=None, order=None, active_test=True,
    // bypass_access=False; the ORM's `search` calls the inherent `_search`,
    // which does not dispatch through the method chain — an override of
    // `_search` in another unit would not be picked up, see the status file).
    let query = recs
        ._search(&odoo_orm::domains::Domain::new(domain)?, 0, None, None, true, false)
        .await?;
    get_query_tax_details_impl(recs, &query, include_without_tax_line).await
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo::prelude::*;
    use odoo_orm::addon::ModelDef;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;
    use odoo_orm::records::Records;

    use super::QUERY_TAX_DETAILS_AML_FIELDS;

    /// A fixture registry with the `account.move.line` class carrying this
    /// unit's methods, on a null cursor (no database involved).
    fn fixture_line_recs() -> Records {
        let mut registry = Registry::init("test_db_tax_details", Vec::new());
        let mut class = ModelClass::new("account.move.line", ModelMeta::new("account.move.line"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("display_type".into(), FieldDef::char("display_type").store(true));
        class.fields.insert("move_id".into(), FieldDef::many2one("move_id", "account.move"));
        for method in super::super::AccountMoveLine.methods() {
            let name = method.name;
            class
                .methods
                .insert(name.to_string(), Arc::new(MethodChain::from_methods(vec![method])));
        }
        registry.set_model("account.move.line", Arc::new(class));
        let env = Environment::null_cursor(Arc::new(registry));
        env.model("account.move.line")
    }

    #[test]
    fn test_aml_fields_match_the_python_tuple() {
        assert_eq!(
            QUERY_TAX_DETAILS_AML_FIELDS,
            [
                "id",
                "move_id",
                "currency_id",
                "company_currency_id",
                "partner_id",
                "tax_repartition_line_id",
                "group_tax_id",
                "tax_line_id",
                "balance",
                "amount_currency",
                "quantity",
                "display_type",
                "account_id",
                "analytic_distribution",
            ],
        );
    }

    /// A hand-built query on the fixture (one where leaf carrying one
    /// parameter), standing for the `_search` result the Python callers pass.
    fn fixture_query(recs: &Records) -> odoo_orm::query::Query {
        let query = odoo_orm::query::Query::new(Some(recs), None, None).unwrap();
        query
            .add_where(
                odoo_tools::sql::SQL::format(
                    "account_move_line.display_type = %s",
                    [odoo_tools::sql::SqlArg::Value(v!("product"))],
                )
                .unwrap(),
            )
            .unwrap();
        query
    }

    #[tokio::test]
    async fn test_get_query_tax_details_splices_the_parts() {
        let recs = fixture_line_recs();
        let query = fixture_query(&recs);
        let sql = super::get_query_tax_details_impl(&recs, &query, false).await.unwrap();
        let (code, params) = sql.sql_tuple();
        // the CTEs of the Python query, in order
        assert!(code.contains("WITH filtered_aml AS MATERIALIZED"), "{code}");
        assert!(code.contains("base_lines AS ("), "{code}");
        assert!(code.contains("tax_lines AS ("), "{code}");
        assert!(code.contains("tax_data AS ("), "{code}");
        assert!(code.contains("aggregated AS ("), "{code}");
        // the spliced FROM / WHERE of the domain query
        assert!(code.contains("FROM \"account_move_line\""), "{code}");
        assert!(code.contains("WHERE account_move_line.display_type = %s"), "{code}");
        // the JOIN form when include_without_tax_line is False (the tax_lines
        // CTE always LEFT JOINs the rel table)
        assert!(code.contains("filtered_aml aml\n                JOIN account_move_line_account_tax_rel rel ON aml.id = rel.account_move_line_id"), "{code}");
        assert!(!code.contains("filtered_aml aml\n                LEFT JOIN account_move_line_account_tax_rel rel"), "{code}");
        // only the where-clause parameters are outer parameters
        assert_eq!(params, vec![v!("product")]);
        // the aml fields select: `id` unwrapped, the others through ANY_VALUE
        assert!(code.contains("\"aml\".\"id\""), "{code}");
        assert!(code.contains("ANY_VALUE(\"aml\".\"move_id\") AS \"move_id\""), "{code}");
        assert!(code.contains("ANY_VALUE(\"aml\".\"analytic_distribution\") AS \"analytic_distribution\""), "{code}");
        // the final SELECT of the Python query
        assert!(code.contains("tax_line_id || '-' || base_line_id AS mapping_id"), "{code}");
        assert!(code.contains("ORDER BY tax_line_id, base_line_id"), "{code}");
    }

    #[tokio::test]
    async fn test_include_without_tax_line_switches_to_left_joins() {
        let recs = fixture_line_recs();
        let query = fixture_query(&recs);
        let sql = super::get_query_tax_details_impl(&recs, &query, true).await.unwrap();
        let (code, params) = sql.sql_tuple();
        assert!(code.contains("LEFT JOIN account_move_line_account_tax_rel rel ON aml.id = rel.account_move_line_id"), "{code}");
        assert!(code.contains("LEFT JOIN account_tax tax ON tax.id = rel.account_tax_id"), "{code}");
        assert!(code.contains("LEFT JOIN (\n                    tax_lines tax_line"), "{code}");
        assert_eq!(params, vec![v!("product")]);
    }

    #[tokio::test]
    async fn test_get_query_tax_details_from_domain_builds_the_search_query() {
        let recs = fixture_line_recs();
        let sql = super::get_query_tax_details_from_domain_impl(
            &recs,
            &v!([v!(["display_type", "=", "product"])]),
            false,
        )
        .await
        .unwrap();
        let (code, _) = sql.sql_tuple();
        // the query of `_search` was spliced in the filtered_aml CTE
        assert!(code.contains("WITH filtered_aml AS MATERIALIZED"), "{code}");
        assert!(code.contains("FROM "), "{code}");
    }

    #[tokio::test]
    async fn test_registered_forms_travel_as_sql_tuples() {
        let recs = fixture_line_recs();
        // the base `_get_extra_query_base_tax_line_mapping` returns an empty SQL
        let ret = recs
            .call("_get_extra_query_base_tax_line_mapping", &[], &Object::new())
            .await
            .unwrap();
        let value = super::ret_value(ret, "extra mapping").unwrap();
        let parts = value.as_slice().unwrap();
        assert_eq!(parts[0], v!(""));
        assert!(parts[1].as_slice().unwrap().is_empty());
        // `_get_query_tax_details_aml_fields` returns the tuple of names
        let ret = recs
            .call("_get_query_tax_details_aml_fields", &[], &Object::new())
            .await
            .unwrap();
        let value = super::ret_value(ret, "aml fields").unwrap();
        let expected_fields: Vec<Value> =
            QUERY_TAX_DETAILS_AML_FIELDS.iter().map(|field| Value::from(*field)).collect();
        assert_eq!(value.as_slice().unwrap(), &expected_fields[..]);
        // `_get_query_tax_details_from_domain` returns the [code, params] pair
        let ret = recs
            .call(
                "_get_query_tax_details_from_domain",
                &[v!([v!(["display_type", "=", "product"])]), v!(false)],
                &Object::new(),
            )
            .await
            .unwrap();
        let value = super::ret_value(ret, "tax details query").unwrap();
        let parts = value.as_slice().unwrap();
        assert!(parts[0].as_str().unwrap().contains("WITH filtered_aml AS MATERIALIZED"));
        // the parameter of the `in` condition the optimizer built from the
        // equality travels with the SQL
        assert_eq!(
            parts[1].as_slice().unwrap(),
            &[Value::Tuple(vec![v!("product")])][..],
        );
        // `_get_query_tax_details` takes the `domain_query` as a query token
        let query = recs._search(
            &odoo_orm::domains::Domain::new(&v!([v!(["display_type", "=", "product"])]))
                .unwrap(),
            0,
            None,
            None,
            true,
            true,
        )
        .await
        .unwrap();
        let ret = recs
            .call(
                "_get_query_tax_details",
                &[query.to_token()],
                &vals!({"include_without_tax_line": false}),
            )
            .await
            .unwrap();
        let value = super::ret_value(ret, "tax details query from token").unwrap();
        let parts = value.as_slice().unwrap();
        assert!(parts[0].as_str().unwrap().contains("WITH filtered_aml AS MATERIALIZED"));
    }
}
