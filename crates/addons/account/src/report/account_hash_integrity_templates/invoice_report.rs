//! Port of `odoo/addons/account/report/account_invoice_report.py`
//! (unit account-rep-account_hash_integrity_templates): the invoices
//! statistics SQL view (`account.invoice.report`) and the two abstract
//! models of the invoice PDF reports (`report.account.report_invoice` and
//! `report.account.report_invoice_with_payments`).

use odoo::prelude::*;
use odoo_orm::prelude::*;
use odoo_tools::sql::{SqlArg, SQL};

use super::{ids_of_value, move_type_values, ret_object, ret_value, selection_static};

// ---------------------------------------------------------------------------
// `AccountInvoiceReport` (account_invoice_report.py:8).
// ---------------------------------------------------------------------------

/// `class AccountInvoiceReport(models.Model)` (account_invoice_report.py:8):
/// the invoices statistics view (`_name = 'account.invoice.report'`,
/// `_description = "Invoices Statistics"`, `_auto = False`,
/// `_rec_name = 'invoice_date'`, `_order = 'invoice_date desc'`).
pub struct AccountInvoiceReport;

impl ModelDef for AccountInvoiceReport {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.invoice.report")   // _name
            .description("Invoices Statistics")     // _description
            .auto(false)                            // _auto = False
            .rec_name("invoice_date")               // _rec_name
            .order("invoice_date desc")             // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // ==== Invoice fields ====
            FieldDef::many2one("move_id", "account.move").readonly(true),
            FieldDef::many2one("journal_id", "account.journal").string("Journal").readonly(true),
            FieldDef::many2one("company_id", "res.company").string("Company").readonly(true),
            FieldDef::many2one("company_currency_id", "res.currency")
                .string("Company Currency")
                .readonly(true),
            FieldDef::many2one("partner_id", "res.partner").string("Partner").readonly(true),
            FieldDef::many2one("commercial_partner_id", "res.partner").string("Main Partner"),
            FieldDef::many2one("country_id", "res.country").string("Country"),
            FieldDef::many2one("invoice_user_id", "res.users").string("Salesperson").readonly(true),
            FieldDef::selection("move_type", selection_static(super::MOVE_TYPE_SELECTION))
                .readonly(true),
            FieldDef::selection(
                "state",
                selection_static(&[
                    ("draft", "Draft"),
                    ("posted", "Open"),
                    ("cancel", "Cancelled"),
                ]),
            )
            .string("Invoice Status")
            .readonly(true),
            FieldDef::selection("payment_state", selection_static(super::PAYMENT_STATE_SELECTION))
                .string("Payment Status")
                .readonly(true),
            FieldDef::many2one("fiscal_position_id", "account.fiscal.position")
                .string("Fiscal Position")
                .readonly(true),
            FieldDef::date("invoice_date").string("Invoice Date").readonly(true),
            // ==== Invoice line fields ====
            FieldDef::float("quantity").string("Product Quantity").readonly(true),
            FieldDef::many2one("product_id", "product.product").string("Product").readonly(true),
            FieldDef::many2one("product_uom_id", "uom.uom").string("Unit").readonly(true),
            FieldDef::many2one("product_categ_id", "product.category")
                .string("Product Category")
                .readonly(true),
            FieldDef::date("invoice_date_due").string("Due Date").readonly(true),
            FieldDef::many2one("account_id", "account.account")
                .string("Revenue/Expense Account")
                .readonly(true),
            FieldDef::monetary("price_subtotal_currency", "currency_id")
                .string("Untaxed Amount in Currency")
                .readonly(true),
            FieldDef::monetary("price_subtotal", "company_currency_id")
                .string("Untaxed Amount")
                .readonly(true)
                .aggregator("sum_currency"),
            FieldDef::monetary("price_total", "company_currency_id")
                .string("Total")
                .readonly(true)
                .aggregator("sum_currency"),
            FieldDef::monetary("price_total_currency", "currency_id")
                .string("Total in Currency")
                .readonly(true),
            FieldDef::monetary("price_average", "company_currency_id")
                .string("Average Price")
                .readonly(true)
                .aggregator("avg_currency"),
            FieldDef::monetary("price_margin", "company_currency_id")
                .string("Margin")
                .readonly(true)
                .aggregator("sum_currency"),
            FieldDef::monetary("inventory_value", "company_currency_id")
                .string("Inventory Value")
                .readonly(true)
                .aggregator("sum_currency"),
            FieldDef::many2one("currency_id", "res.currency").string("Currency").readonly(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_read_group_select", _read_group_select)]
    }
}

/// The `_table_sql` property (account_invoice_report.py:82-92): the SQL view
/// of the model, built from the `account.move.line` query of the day.
///
/// The Python property is the model's `_table_sql`; the port's
/// [`ModelMeta::table_sql`] only carries static SQL text and
/// [`Records::table_sql`](odoo_orm::models_schema::Records::table_sql) does
/// not consult model-defined producers yet, so the property is ported as this
/// function (the integrator wires it once the ORM has a dynamic `_table_sql`
/// hook — see the status file).
pub async fn _table_sql(recs: &Records) -> OdooResult<SQL> {
    // today = fields.Date.context_today(self)
    let today = odoo_orm::fields_temporal::date_context_today(recs, None).await?;
    // self.env['account.move.line'].check_access('read')
    recs.model("account.move.line")
        .call("check_access", &[v!("read")], &Object::new())
        .await?;
    // query = self.env['account.move.line'].sudo().with_context(date_to=today)._search(...)
    let aml = recs
        .model("account.move.line")
        .sudo(true)
        .with_context(vals! {"date_to": Value::Date(today)});
    let domain = v!([
        v!(["move_type", "in", Value::from_vec(move_type_values())]),
        v!(["account_id", "!=", false]),
        v!(["display_type", "=", "product"]),
    ]);
    let query_value = ret_value(aml.call("_search", &[domain], &Object::new()).await?, "_search")?;
    let Some(query) = odoo_orm::query::Query::from_token(&query_value) else {
        return Err(OdooError::internal(
            "account.move.line._search() did not return a query token",
        ));
    };
    // query.add_where(SQL("%s = %s", query.table._sudo().move_id.company_id,
    //                     query.table.company_id))
    let company_of_move = query.table().sudo(true).get_path_sql("move_id.company_id").await?;
    let company = query.table().get_field_sql("company_id").await?;
    query.add_where(SQL::format(
        "%s = %s",
        [SqlArg::Sql(company_of_move), SqlArg::Sql(company)],
    )?)?;
    // return query.subselect(*self._select_list(query.table))
    let select_list = _select_list(&query.table()).await?;
    query.subselect(&select_list)
}

/// `_select_list(self, table: TableSQL)` (account_invoice_report.py:94): the
/// columns of the subselect of `_table_sql`, expressed on the
/// `account.move.line` query table.
///
/// Not registered as a method: its `table` argument is a `TableSQL`, which
/// cannot travel through a dynamic call (contract §14), and the Python tree
/// only calls it from the `_table_sql` property.
pub async fn _select_list(table: &odoo_orm::query::TableSQL) -> OdooResult<Vec<SQL>> {
    let in_out_sign = SQL::format(
        "CASE WHEN %s IN ('in_invoice','out_refund','in_receipt') THEN -1 ELSE 1 END",
        [SqlArg::Sql(table.get_path_sql("move_id.move_type").await?)],
    )?;
    let uom_ratio = SQL::format(
        "(COALESCE(%s, 1) / NULLIF(COALESCE(%s, 1), 0.0))",
        [
            SqlArg::Sql(table.get_path_sql("product_uom_id.factor").await?),
            SqlArg::Sql(table.get_path_sql("product_id.uom_id.factor").await?),
        ],
    )?;
    let quantity = SQL::format(
        "%s * %s",
        [
            SqlArg::Sql(table.get_field_sql("quantity").await?),
            SqlArg::Sql(uom_ratio),
        ],
    )?;
    // table_with_company = table._with_model(table._model.with_context(
    //     sql_company_id=table.company_id))
    let table_with_company = table_with_sql_company_id(table).await?;
    let standard_price = table_with_company.get_path_sql("product_id.standard_price").await?;
    Ok(vec![
        table.id()?,
        table.get_field_sql("move_id").await?,
        table.get_field_sql("product_id").await?,
        table.get_field_sql("account_id").await?,
        table.get_field_sql("journal_id").await?,
        table.get_field_sql("company_id").await?,
        table.get_field_sql("currency_id").await?,
        table.get_field_sql("company_currency_id").await?,
        SQL::format(
            "%s AS commercial_partner_id",
            [SqlArg::Sql(table.get_field_sql("partner_id").await?)],
        )?,
        table.get_path_sql("move_id.state").await?,
        table.get_path_sql("move_id.move_type").await?,
        table.get_path_sql("move_id.partner_id").await?,
        table.get_path_sql("move_id.invoice_user_id").await?,
        table.get_path_sql("move_id.fiscal_position_id").await?,
        table.get_path_sql("move_id.payment_state").await?,
        table.get_path_sql("move_id.invoice_date").await?,
        table.get_path_sql("move_id.invoice_date_due").await?,
        table.get_path_sql("partner_id.country_id").await?,
        SQL::format(
            "%s AS product_uom_id",
            [SqlArg::Sql(table.get_path_sql("product_id.uom_id").await?)],
        )?,
        SQL::format(
            "%s AS product_categ_id",
            [SqlArg::Sql(table.get_path_sql("product_id.categ_id").await?)],
        )?,
        SQL::format(
            "%s * %s AS quantity",
            [SqlArg::Sql(quantity.clone()), SqlArg::Sql(in_out_sign.clone())],
        )?,
        SQL::format(
            "%s * %s AS price_subtotal_currency",
            [
                SqlArg::Sql(table.get_field_sql("price_subtotal").await?),
                SqlArg::Sql(in_out_sign.clone()),
            ],
        )?,
        SQL::format(
            "-%s AS price_subtotal",
            [SqlArg::Sql(table.get_field_sql("balance").await?)],
        )?,
        SQL::format(
            "%s * %s / %s AS price_total",
            [
                SqlArg::Sql(table.get_field_sql("price_total").await?),
                SqlArg::Sql(in_out_sign.clone()),
                SqlArg::Sql(table.get_path_sql("move_id.invoice_currency_rate").await?),
            ],
        )?,
        SQL::format(
            "%s * %s AS price_total_currency",
            [
                SqlArg::Sql(table.get_field_sql("price_total").await?),
                SqlArg::Sql(in_out_sign.clone()),
            ],
        )?,
        SQL::format(
            "-COALESCE((%s / NULLIF(%s, 0.0)) * %s, 0.0) AS price_average",
            [
                SqlArg::Sql(table.get_field_sql("balance").await?),
                SqlArg::Sql(quantity.clone()),
                SqlArg::Sql(in_out_sign.clone()),
            ],
        )?,
        SQL::format(
            r#"
                CASE
                    WHEN %s NOT IN ('out_invoice', 'out_receipt', 'out_refund') THEN 0.0
                    WHEN %s = 'out_refund' THEN -%s + %s * COALESCE(%s, 0.0)
                    ELSE -%s - %s * COALESCE(%s, 0.0)
                END AS price_margin
                "#,
            [
                SqlArg::Sql(table.get_field_sql("move_type").await?),
                SqlArg::Sql(table.get_field_sql("move_type").await?),
                SqlArg::Sql(table.get_field_sql("balance").await?),
                SqlArg::Sql(quantity.clone()),
                SqlArg::Sql(standard_price.clone()),
                SqlArg::Sql(table.get_field_sql("balance").await?),
                SqlArg::Sql(quantity.clone()),
                SqlArg::Sql(standard_price.clone()),
            ],
        )?,
        SQL::format(
            "-%s * %s * COALESCE(%s, 0.0) AS inventory_value",
            [SqlArg::Sql(quantity), SqlArg::Sql(in_out_sign), SqlArg::Sql(standard_price)],
        )?,
    ])
}

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// `table._with_model(table._model.with_context(sql_company_id=table.company_id))`
/// (account_invoice_report.py:98): rebind the table on the model with the
/// SQL of the company column in the context. A `Value` cannot carry an `SQL`
/// object (contract §14), and the company-dependent `standard_price` it feeds
/// is itself a todo in the ORM's `field_to_sql` (orm-search, fields.py:1378),
/// so the exact context value cannot be represented yet.
async fn table_with_sql_company_id(table: &odoo_orm::query::TableSQL) -> OdooResult<odoo_orm::query::TableSQL> {
    let _ = table;
    todo!("TODO(port): account_invoice_report.py:98 with_context(sql_company_id=<SQL object>) — a Value cannot carry an SQL object; needs the company-dependent to_sql (orm-search, fields.py:1378)")
}

odoo_orm::method! {
    /// `_read_group_select(self, table, aggregate_spec)`
    /// (account_invoice_report.py:147): Calculate the average price as a
    /// quantity-weighted average in company currency.
    ///
    /// The registered form binds ``aggregate_spec`` and takes the FROM table
    /// from the recordset, like the base implementation does (a `TableSQL`
    /// cannot travel through a dynamic call; the registered form returns the
    /// SQL text).
    pub async fn _read_group_select(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let aggregate_spec: String = p.get("aggregate_spec", String::new())?;
        p.done()?;
        if aggregate_spec != "price_average:avg_currency" {
            return cx.call_super(recs, args, kwargs).await;
        }
        // super()._read_group_select(table, 'price_subtotal:sum_currency')
        let price_subtotal = ret_value(
            cx.call_super(recs, &[v!("price_subtotal:sum_currency")], &Object::new()).await?,
            "_read_group_select",
        )?;
        let table = odoo_orm::models_search::table_of(recs)?;
        let sql = SQL::format(
            "COALESCE(%s / NULLIF(SUM(%s), 0.0), 0)",
            [
                // the registered base returns the SQL text (its parameters
                // cannot travel through the call convention)
                SqlArg::Sql(SQL::new(price_subtotal.to_string())?),
                SqlArg::Sql(table.get_field_sql("quantity").await?),
            ],
        )?;
        Ok(Ret::Value(Value::from(sql.sql_tuple().0)))
    }
}

// ---------------------------------------------------------------------------
// `ReportAccountReport_Invoice` (account_invoice_report.py:158).
// ---------------------------------------------------------------------------

/// `class ReportAccountReport_Invoice(models.AbstractModel)`
/// (account_invoice_report.py:158): `_name =
/// 'report.account.report_invoice'`, `_description = 'Account report without
/// payment lines'`.
pub struct ReportAccountReportInvoice;

impl ModelDef for ReportAccountReportInvoice {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("report.account.report_invoice")        // _name
            .description("Account report without payment lines") // _description
            .abstract_()                                         // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_get_report_values", _get_report_values).model(),
        ]
    }
}

odoo_orm::method! {
    /// `_get_report_values(self, docids, data=None)`
    /// (account_invoice_report.py:163, `@api.model`).
    pub async fn _get_report_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let docids: Value = p.get("docids", Value::Array(Vec::new()))?;
        let data: Value = p.opt("data")?.unwrap_or(Value::Null);
        p.done()?;
        // docs = self.env['account.move'].browse(docids)
        let docs = recs.model("account.move").browse(ids_of_value(&docids));

        let mut qr_code_urls = Object::new();
        for invoice in docs.iter() {
            if !invoice.get("display_qr_code").await?.is_truthy() {
                continue;
            }
            // `invoice._generate_qr_code(silent_errors=data['report_type'] == 'html')`
            // — Python reads the key on every invoice with a QR code (a
            // missing data or key is the Python TypeError / KeyError)
            let report_type = match data.as_object() {
                Some(object) => object.get("report_type").cloned().ok_or_else(|| {
                    OdooError::internal("KeyError: 'report_type'")
                })?,
                None => return Err(OdooError::internal("'NoneType' object is not subscriptable")),
            };
            let new_code_url = ret_value(
                invoice
                    .call(
                        "_generate_qr_code",
                        &[],
                        &vals! {"silent_errors": report_type.py_eq(&v!("html"))},
                    )
                    .await?,
                "account.move._generate_qr_code",
            )?;
            if new_code_url.is_truthy() {
                // `qr_code_urls[invoice.id] = new_code_url` — the port keys by
                // the id (an object key is a string)
                qr_code_urls.insert(
                    super::db_id(&invoice.id()?)?.to_string(),
                    new_code_url,
                );
            }
        }

        Ok(Ret::Value(v!({
            "doc_ids": docids,
            "doc_model": "account.move",
            // `docs` cannot travel in a `Value` (contract §14); the ids, like
            // the rendering context of ir.actions.report keeps
            "docs": Value::from_vec(docs.ids().iter().map(Id::to_value).collect::<Vec<_>>()),
            "qr_code_urls": Value::Object(qr_code_urls),
        })))
    }
}

// ---------------------------------------------------------------------------
// `ReportAccountReport_Invoice_With_Payments` (account_invoice_report.py:181).
// ---------------------------------------------------------------------------

/// `class ReportAccountReport_Invoice_With_Payments(models.AbstractModel)`
/// (account_invoice_report.py:181): `_name =
/// 'report.account.report_invoice_with_payments'`, `_description = 'Account
/// report with payment lines'`, `_inherit =
/// ['report.account.report_invoice']`.
pub struct ReportAccountReportInvoiceWithPayments;

impl ModelDef for ReportAccountReportInvoiceWithPayments {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // `_name` and `_inherit`: a redefinition inheriting the parent model.
        ModelMeta {
            inherit: vec!["report.account.report_invoice".to_string()],
            ..ModelMeta::new("report.account.report_invoice_with_payments")
                .description("Account report with payment lines")
                .abstract_()
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_get_report_values", _get_report_values_with_payments).model(),
        ]
    }
}

odoo_orm::method! {
    /// `_get_report_values(self, docids, data=None)`
    /// (account_invoice_report.py:187, `@api.model`).
    pub async fn _get_report_values_with_payments(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let docids: Value = p.get("docids", Value::Array(Vec::new()))?;
        let data: Value = p.opt("data")?.unwrap_or(Value::Null);
        p.done()?;
        // rslt = super()._get_report_values(docids, data)
        let mut rslt = ret_object(
            cx.call_super(recs, &[docids, data.clone()], &Object::new()).await?,
            "_get_report_values",
        )?;
        // rslt['report_type'] = data.get('report_type') if data else ''
        let report_type = if data.is_truthy() {
            match data.as_object() {
                Some(object) => object.get("report_type").cloned().unwrap_or(Value::Null),
                None => return Err(OdooError::internal("'X' object has no attribute 'get'")),
            }
        } else {
            v!("")
        };
        rslt.insert("report_type".to_string(), report_type);
        Ok(Ret::Value(Value::Object(rslt)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `currency_field` parameter of a monetary field.
    fn monetary_currency_field(field: &FieldDef) -> Option<String> {
        match &field.args {
            odoo_orm::fields::FieldArgs::Monetary { currency_field } => currency_field.clone(),
            _ => None,
        }
    }

    /// The `account.invoice.report` class shape: the SQL view with its
    /// fields, `_auto = False` and the `_read_group_select` override.
    #[test]
    fn test_invoice_report_shape() {
        let report = AccountInvoiceReport;
        assert_eq!(report.module(), "account");
        let meta = report.meta();
        assert_eq!(meta.name.as_deref(), Some("account.invoice.report"));
        assert_eq!(meta.description.as_deref(), Some("Invoices Statistics"));
        assert!(!meta.auto, "_auto = False");
        assert_eq!(meta.rec_name.as_deref(), Some("invoice_date"));
        assert_eq!(meta.order.as_deref(), Some("invoice_date desc"));

        let fields = report.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "move_id", "journal_id", "company_id", "company_currency_id", "partner_id",
                "commercial_partner_id", "country_id", "invoice_user_id", "move_type", "state",
                "payment_state", "fiscal_position_id", "invoice_date", "quantity", "product_id",
                "product_uom_id", "product_categ_id", "invoice_date_due", "account_id",
                "price_subtotal_currency", "price_subtotal", "price_total",
                "price_total_currency", "price_average", "price_margin", "inventory_value",
                "currency_id",
            ]
        );
        // `price_subtotal`: monetary on company_currency_id, sum_currency
        let price_subtotal = fields.iter().find(|f| f.name == "price_subtotal").unwrap();
        assert_eq!(price_subtotal.readonly, Some(true));
        assert_eq!(price_subtotal.aggregator.as_deref(), Some("sum_currency"));
        assert_eq!(monetary_currency_field(price_subtotal).as_deref(), Some("company_currency_id"));
        // `price_average`: avg_currency
        let price_average = fields.iter().find(|f| f.name == "price_average").unwrap();
        assert_eq!(price_average.aggregator.as_deref(), Some("avg_currency"));
        // `price_subtotal_currency`: monetary on currency_id
        let price_subtotal_currency = fields.iter().find(|f| f.name == "price_subtotal_currency").unwrap();
        assert_eq!(monetary_currency_field(price_subtotal_currency).as_deref(), Some("currency_id"));
        // the payment_state selection is the PAYMENT_STATE_SELECTION table
        let payment_state = fields.iter().find(|f| f.name == "payment_state").unwrap();
        let odoo_orm::fields::FieldArgs::Selection {
            selection: Some(odoo_orm::fields::SelectionSpec::Static(pairs)),
            ..
        } = &payment_state.args
        else {
            panic!("payment_state carries a static selection");
        };
        assert_eq!(pairs.len(), super::super::PAYMENT_STATE_SELECTION.len());
        assert_eq!(pairs[0].0, "not_paid");

        let methods = report.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_read_group_select"]);
    }

    /// The two report models: names, descriptions, inherit, `_get_report_values`.
    #[test]
    fn test_report_invoice_models_shape() {
        let invoice = ReportAccountReportInvoice;
        let meta = invoice.meta();
        assert_eq!(meta.name.as_deref(), Some("report.account.report_invoice"));
        assert_eq!(meta.description.as_deref(), Some("Account report without payment lines"));
        assert!(meta.abstract_);
        assert!(meta.inherit.is_empty());
        let methods = invoice.methods();
        assert_eq!(methods.iter().map(|m| m.name).collect::<Vec<_>>(), vec!["_get_report_values"]);
        assert!(methods[0].flags.model);

        let with_payments = ReportAccountReportInvoiceWithPayments;
        let meta = with_payments.meta();
        assert_eq!(
            meta.name.as_deref(),
            Some("report.account.report_invoice_with_payments"),
        );
        assert_eq!(meta.description.as_deref(), Some("Account report with payment lines"));
        assert!(meta.abstract_);
        // `_inherit = ['report.account.report_invoice']` alongside `_name`
        assert_eq!(meta.inherit, vec!["report.account.report_invoice".to_string()]);
        let methods = with_payments.methods();
        assert_eq!(methods.iter().map(|m| m.name).collect::<Vec<_>>(), vec!["_get_report_values"]);
        assert!(methods[0].flags.model);
    }
}
