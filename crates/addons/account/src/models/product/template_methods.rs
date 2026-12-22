//! Port of the `ProductTemplate` methods of
//! `odoo/addons/account/models/product.py` lines 125-332 (unit
//! account-mdl-product): the product-account helpers, the valuation / cost
//! method / tax-string computes, the UoM constraint, the default-taxes
//! enforcement and the create/write overrides. The `ModelDef` description
//! lives in the sibling [`super::template`] module.

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::models_recordset::BoxedPredicate;
use odoo_orm::records::Records;

use super::{
    call_object, call_value, command, db_id, format_amount_env, id_value, ids_list_value_of,
    ids_of_value, into_recs, rec_ids_value, recs_of_value, split_every_in_max, value_eq,
};

// ---------------------------------------------------------------------------
// Product accounts (product.py:125-174)
// ---------------------------------------------------------------------------

/// `_get_category_account(self, field_name, company_field=None)` body
/// (product.py:150): the first account defined on the product category
/// hierarchy for the given field, falling back on the company's
/// `company_field` account when none is found on the hierarchy. The port
/// returns the `account.account` recordset (the registered method turns it
/// into the dynamic-call shape).
///
/// The Python dict of recordsets of `_get_product_accounts` /
/// `get_product_accounts` travels as ids (a `Records` cannot be stored in a
/// `Value`, contract §14) — see the status file.
pub(crate) async fn get_category_account_recs(
    recs: &Records,
    field_name: &str,
    company_field: Option<&str>,
) -> OdooResult<Records> {
    let mut categ = recs.recs("categ_id").await?;
    while !categ.is_empty() {
        let account = categ.get(field_name).await?;
        if account.is_truthy() {
            return Ok(recs.model("account.account").browse(ids_of_value(&account)));
        }
        categ = categ.recs("parent_id").await?;
    }
    if let Some(company_field) = company_field {
        // (self.company_id or self.env.company).sudo()[company_field].with_env(self.env)
        let own = recs.recs("company_id").await?;
        let company = if own.is_empty() { recs.env().company().await? } else { own };
        let account = company.sudo(true).get(company_field).await?;
        return Ok(recs.model("account.account").browse(ids_of_value(&account)));
    }
    Ok(recs.model("account.account"))
}

odoo_orm::method! {
    /// `_get_category_account(self, field_name, company_field=None)`
    /// (product.py:150).
    pub async fn _get_category_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let company_field: Option<String> = p.opt("company_field")?;
        p.done()?;
        let account = get_category_account_recs(recs, &field_name, company_field.as_deref()).await?;
        Ok(Ret::Records(account))
    }
}

odoo_orm::method! {
    /// `_get_product_accounts(self)` (product.py:125): the income, expense,
    /// stock valuation and stock variation accounts of the product. Cached
    /// for the transaction: this is called once per product for every product
    /// involved in a valuation report/closing, and doesn't account for
    /// account/category changes made within the same transaction.
    ///
    /// The Python `self.env.cr.cache.setdefault('account_product_accounts', {})`
    /// is the cursor's `cache` map of the port, keyed by the
    /// `(product_id, company_id)` tuple rendered as a string; the dict values
    /// (recordsets) travel as their ids.
    pub async fn _get_product_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = recs.env().company().await?;
        let product_id = db_id(&recs.id()?)?;
        let company_id = company.ids().first().and_then(Id::as_i64).unwrap_or(0);
        let key = format!("account_product_accounts:{product_id}:{company_id}");
        {
            // Copy: some overrides mutate the returned dict in place
            // (e.g. `mrp_account`, `l10n_de`).
            let cache = recs.env().cr().cache.lock().expect("cursor cache");
            if let Some(cached) = cache.get(&key) {
                return Ok(Ret::Value(cached.clone()));
            }
        }
        let stock_valuation = into_recs(
            recs.call(
                "_get_category_account",
                &[],
                &vals! {"field_name": "property_stock_valuation_account_id", "company_field": "account_stock_valuation_id"},
            )
            .await?,
            &recs.model("account.account"),
        )?;
        let income = {
            let own = recs.get("property_account_income_id").await?;
            if own.is_truthy() {
                own
            } else {
                id_value(&into_recs(
                    recs.call(
                        "_get_category_account",
                        &[],
                        &vals! {"field_name": "property_account_income_categ_id", "company_field": "income_account_id"},
                    )
                    .await?,
                    &recs.model("account.account"),
                )?)?
            }
        };
        let expense = {
            let own = recs.get("property_account_expense_id").await?;
            if own.is_truthy() {
                own
            } else {
                id_value(&into_recs(
                    recs.call(
                        "_get_category_account",
                        &[],
                        &vals! {"field_name": "property_account_expense_categ_id", "company_field": "expense_account_id"},
                    )
                    .await?,
                    &recs.model("account.account"),
                )?)?
            }
        };
        let mut accounts = Object::new();
        accounts.insert("income".to_string(), income);
        accounts.insert("expense".to_string(), expense);
        accounts.insert("stock_valuation".to_string(), id_value(&stock_valuation)?);
        accounts.insert(
            "stock_variation".to_string(),
            stock_valuation.get("account_stock_variation_id").await?,
        );
        // Copy: some overrides mutate the returned dict in place
        recs.env().cr().cache.lock().expect("cursor cache").insert(key, Value::Object(accounts.clone()));
        Ok(Ret::Value(Value::Object(accounts)))
    }
}

odoo_orm::method! {
    /// `get_product_accounts(self, fiscal_pos=None)` (product.py:166): the
    /// accounts mapped through the fiscal position. `stock_journal` is an
    /// `account.journal`, not an `account.account`: it doesn't go through the
    /// fiscal-position account mapping.
    pub async fn get_product_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fiscal_pos: Option<Value> = p.opt("fiscal_pos")?;
        p.done()?;
        let accounts = call_object(recs, "_get_product_accounts", &[], &Object::new()).await?;
        let fpos = match &fiscal_pos {
            Some(value) if value.is_truthy() => {
                recs_of_value(value, &recs.model("account.fiscal.position"))
            }
            _ => recs.model("account.fiscal.position"),
        };
        let mut result = Object::new();
        for (key, account_value) in &accounts {
            let account = recs.model("account.account").browse(ids_of_value(account_value));
            let mapped = call_value(&fpos, "map_account", &[rec_ids_value(&account)?], &Object::new()).await?;
            result.insert(key.clone(), mapped);
        }
        let stock_journal = recs.recs("categ_id").await?.get("property_stock_journal").await?;
        let stock_journal = if stock_journal.is_truthy() {
            stock_journal
        } else {
            recs.env().company().await?.get("account_stock_journal_id").await?
        };
        result.insert("stock_journal".to_string(), stock_journal);
        Ok(Ret::Value(Value::Object(result)))
    }
}

// ---------------------------------------------------------------------------
// Computes and search (product.py:176-241)
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_fiscal_country_codes(self)` (product.py:178): the fiscal
    /// country codes of the record's company, or of the allowed companies.
    pub async fn _compute_fiscal_country_codes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let own_company = record.recs("company_id").await?;
            let allowed_companies = if !own_company.is_empty() { own_company } else { recs.env().companies().await? };
            let codes = allowed_companies.mapped("account_fiscal_country_id.code").await?;
            let joined = codes.iter().map(Value::to_string).collect::<Vec<_>>().join(",");
            record.set("fiscal_country_codes", joined).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_search_valuation(self, operator, value)` (product.py:183): the
    /// domain matching the products valued the given way in the current
    /// company.
    pub async fn _search_valuation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if operator != "=" {
            return Err(OdooError::user(
                "You can only use the '=' operator to search on valuation field.",
            ));
        }
        if !matches!(value.as_str(), Some("periodic") | Some("real_time")) {
            return Err(OdooError::user(
                "Only the value 'periodic' and 'real_time' are accepted to search on valuation field.",
            ));
        }
        let domain_categ = Domain::new(&v!([v!(["categ_id.property_valuation", operator.clone(), value.clone()])]))?;
        let mut domain_company = Domain::new(&v!([
            v!("|"),
            v!(["categ_id.property_valuation", "=", null]),
            v!(["categ_id", "=", null]),
            v!(["company_id.inventory_valuation", operator.clone(), value.clone()]),
        ]))?;
        let company = recs.env().company().await?;
        let inventory_valuation = company.get("inventory_valuation").await?;
        if inventory_valuation.is_truthy() && value_eq(&inventory_valuation, &value) {
            domain_company = Domain::new(&v!([
                v!("|"),
                v!(["categ_id.property_valuation", "=", null]),
                v!(["categ_id", "=", null]),
                v!("|"),
                v!(["company_id.inventory_valuation", operator.clone(), value.clone()]),
                v!(["company_id", "=", null]),
            ]))?;
        }
        let products_domain = call_value(&company, "_get_inventory_valuation_products_domain", &[], &Object::new()).await?;
        let result = Domain::new(&products_domain)?.and_(domain_company.or_(domain_categ));
        Ok(Ret::Value(Value::from_vec(result.iter_legacy())))
    }
}

odoo_orm::method! {
    /// `_compute_valuation(self)` (product.py:197): the valuation of the
    /// product, from its category in the context company.
    pub async fn _compute_valuation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for product_template in recs.iter() {
            let is_storable = product_template.get("is_storable").await?;
            if !is_storable.is_truthy() {
                product_template.set("valuation", Value::Bool(false)).await?;
                continue;
            }
            let own_company = product_template.recs("company_id").await?;
            let env_company = recs.env().company().await?;
            // if not company or self.env.company.filtered_domain([('id', 'child_of', company.id)]):
            //     company = self.env.company
            let company = if own_company.is_empty() {
                env_company.clone()
            } else {
                let child_of = Domain::new(&v!([v!(["id", "child_of", id_value(&own_company)?])]))?;
                let in_env_company = env_company.filtered_domain(&child_of).await?;
                if !in_env_company.is_empty() { env_company.clone() } else { own_company }
            };
            let valuation = product_template
                .recs("categ_id")
                .await?
                .with_company(&company)
                .await?
                .get("property_valuation")
                .await?;
            let valuation = if valuation.is_truthy() { valuation } else { company.get("inventory_valuation").await? };
            product_template.set("valuation", valuation).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_cost_method(self)` (product.py:209): the cost method of the
    /// product, from its category in the context company.
    pub async fn _compute_cost_method(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for product_template in recs.iter() {
            let own_company = product_template.recs("company_id").await?;
            let env_company = recs.env().company().await?;
            let company = if own_company.is_empty() {
                env_company.clone()
            } else {
                let child_of = Domain::new(&v!([v!(["id", "child_of", id_value(&own_company)?])]))?;
                let in_env_company = env_company.filtered_domain(&child_of).await?;
                if !in_env_company.is_empty() { env_company.clone() } else { own_company }
            };
            let cost_method = product_template
                .recs("categ_id")
                .await?
                .with_company(&company)
                .await?
                .sudo(true)
                .get("property_cost_method")
                .await?;
            let cost_method = if cost_method.is_truthy() { cost_method } else { company.sudo(true).get("cost_method").await? };
            product_template.set("cost_method", cost_method).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_tax_string(self)` (product.py:221).
    pub async fn _compute_tax_string(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let price = record.get("list_price").await?;
            let tax_string = call_value(&record, "_construct_tax_string", &[price], &Object::new()).await?;
            record.set("tax_string", tax_string).await?;
        }
        Ok(Ret::None)
    }
}

/// `currency.compare_amounts(amount, compare_to)` through the dynamic
/// dispatch: truthy when the amounts differ.
async fn compare_amounts(currency: &Records, amount: &Value, compare_to: &Value) -> OdooResult<bool> {
    Ok(call_value(currency, "compare_amounts", &[amount.clone(), compare_to.clone()], &Object::new())
        .await?
        .is_truthy())
}

odoo_orm::method! {
    /// `_construct_tax_string(self, price)` (product.py:225): the
    /// `"(= ... Incl. Taxes, ... Excl. Taxes)"` suffix of the product price.
    pub async fn _construct_tax_string(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let price: Value = p.get("price", Value::Null)?;
        p.done()?;
        let currency = recs.recs("currency_id").await?;
        let taxes = recs.recs("taxes_id").await?;
        let company = recs.env().company().await?;
        let filtered = into_recs(
            taxes.call("_filter_taxes_by_company", &[rec_ids_value(&company)?], &Object::new()).await?,
            &taxes,
        )?;
        // compute_all(price, product=self, partner=self.env['res.partner'])
        let res = call_object(
            &filtered,
            "compute_all",
            &[price.clone()],
            &vals! {"product": id_value(recs)?, "partner": Value::Bool(false)},
        )
        .await?;
        let mut joined: Vec<String> = Vec::new();
        let float_of = |value: &Value, what: &str| {
            value
                .to_f64()
                .ok_or_else(|| OdooError::internal(format!("compute_all: {what} is not a number")))
        };
        let included = res.get("total_included").cloned().unwrap_or(Value::Bool(false));
        if compare_amounts(&currency, &included, &price).await? {
            let amount = format_amount_env(recs, float_of(&included, "total_included")?, &currency).await?;
            joined.push(format!("{amount} Incl. Taxes"));
        }
        let excluded = res.get("total_excluded").cloned().unwrap_or(Value::Bool(false));
        if compare_amounts(&currency, &excluded, &price).await? {
            let amount = format_amount_env(recs, float_of(&excluded, "total_excluded")?, &currency).await?;
            joined.push(format!("{amount} Excl. Taxes"));
        }
        let tax_string = if !joined.is_empty() { format!("(= {})", joined.join(", ")) } else { " ".to_string() };
        Ok(Ret::Value(Value::from(tax_string)))
    }
}

// ---------------------------------------------------------------------------
// Constraints, onchange, default taxes (product.py:243-293)
// ---------------------------------------------------------------------------

/// The SQL of `_check_uom_not_in_invoice` (product.py:246-257), verbatim.
static CHECK_UOM_SQL: &str = "\
            SELECT prod_template.id\n\
              FROM account_move_line line\n\
              JOIN product_product prod_variant ON line.product_id = prod_variant.id\n\
              JOIN product_template prod_template ON prod_variant.product_tmpl_id = prod_template.id\n\
              JOIN uom_uom template_uom ON prod_template.uom_id = template_uom.id\n\
              JOIN uom_uom line_uom ON line.product_uom_id = line_uom.id\n\
             WHERE prod_template.id IN %s\n\
               AND line.parent_state = 'posted'\n\
               AND template_uom.id != line_uom.id\n\
             LIMIT 1\n\
        ";

odoo_orm::method! {
    /// `_check_uom_not_in_invoice(self)` (product.py:244): the UoM of a
    /// product already used on posted entries cannot change.
    pub async fn _check_uom_not_in_invoice(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.model("product.template").call("flush_model", &[v!(["uom_id"])], &Object::new()).await?;
        let ids = Value::Tuple(recs.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>());
        recs.env().cr().execute(CHECK_UOM_SQL, &[ids]).await?;
        let rows = recs.env().cr().fetchall().await?;
        if !rows.is_empty() {
            return Err(OdooError::validation(
                "This product is already being used in posted Journal Entries.\n\
                 If you want to change its Unit of Measure, please archive this product and create a new one.",
            ));
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_type(self)` (product.py:265): a combo product carries no
    /// taxes; then the base onchange runs.
    pub async fn _onchange_type(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if value_eq(&recs.get("type").await?, &v!("combo")) {
            recs.set("taxes_id", Value::Bool(false)).await?;
            recs.set("supplier_taxes_id", Value::Bool(false)).await?;
        }
        // return super()._onchange_type()
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `_force_default_sale_tax(self, companies)` (product.py:271): link the
    /// default sale taxes of ``companies`` on all the records, by chunks of
    /// `IN_MAX` ids.
    pub async fn _force_default_sale_tax(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies: Value = p.get("companies", Value::Null)?;
        p.done()?;
        let companies_recs = recs.model("res.company").browse(ids_of_value(&companies));
        let default_customer_taxes = companies_recs
            .filtered_field("account_sale_tax_id")
            .await?
            .mapped_recs("account_sale_tax_id")
            .await?;
        if default_customer_taxes.is_empty() {
            return Ok(Ret::None);
        }
        let links: Vec<Value> = default_customer_taxes
            .ids()
            .iter()
            .filter_map(Id::as_i64)
            .map(|id| command(odoo_orm::commands::link(id)))
            .collect();
        for sub_ids in split_every_in_max(recs.int_ids()?) {
            let chunk = recs.browse(sub_ids);
            chunk.write(vals! {"taxes_id": Value::from_vec(links.clone())}).await?;
            chunk.invalidate_recordset(Some(&["taxes_id"]), true).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_force_default_purchase_tax(self, companies)` (product.py:281): the
    /// purchase twin of `_force_default_sale_tax`.
    pub async fn _force_default_purchase_tax(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies: Value = p.get("companies", Value::Null)?;
        p.done()?;
        let companies_recs = recs.model("res.company").browse(ids_of_value(&companies));
        let default_supplier_taxes = companies_recs
            .filtered_field("account_purchase_tax_id")
            .await?
            .mapped_recs("account_purchase_tax_id")
            .await?;
        if default_supplier_taxes.is_empty() {
            return Ok(Ret::None);
        }
        let links: Vec<Value> = default_supplier_taxes
            .ids()
            .iter()
            .filter_map(Id::as_i64)
            .map(|id| command(odoo_orm::commands::link(id)))
            .collect();
        for sub_ids in split_every_in_max(recs.int_ids()?) {
            let chunk = recs.browse(sub_ids);
            chunk.write(vals! {"supplier_taxes_id": Value::from_vec(links.clone())}).await?;
            chunk.invalidate_recordset(Some(&["supplier_taxes_id"]), true).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_force_default_tax(self, companies)` (product.py:291).
    pub async fn _force_default_tax(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies: Value = p.get("companies", Value::Null)?;
        p.done()?;
        recs.call("_force_default_sale_tax", &[companies.clone()], &Object::new()).await?;
        recs.call("_force_default_purchase_tax", &[companies], &Object::new()).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Create / write (product.py:295-311)
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `create(self, vals_list)` (product.py:296): a product available to all
    /// companies should have the default taxes of the other companies as
    /// well. sudo() is used since we're going to need to fetch all the other
    /// companies default taxes which the user may not have access to.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals_list: Option<Value> = p.opt("vals_list")?;
        p.done()?;
        let products = into_recs(cx.call_super(recs, args, kwargs).await?, recs)?;
        // other_companies = self.env['res.company'].sudo().search(['!', ('id', 'child_of', self.env.companies.ids)])
        let env_companies = recs.env().companies().await?;
        let domain = Value::from_vec(vec![
            v!("!"),
            v!(["id", "child_of", ids_list_value_of(&env_companies)]),
        ]);
        let other_companies = recs.model("res.company").sudo(true).search(&domain, 0, None, None).await?;
        if !other_companies.is_empty() && !products.is_empty() {
            let products_without_company = products
                .filtered(|p| {
                    Box::pin(async move {
                        let company = p.get("company_id").await?;
                        let product_type = p.get("type").await?;
                        Ok(!company.is_truthy() && !value_eq(&product_type, &v!("combo")))
                    }) as BoxedPredicate<'_>
                })
                .await?
                .sudo(true);
            products_without_company
                .call("_force_default_tax", &[rec_ids_value(&other_companies)?], &Object::new())
                .await?;
        }
        Ok(products.into())
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (product.py:307): combo products carry no taxes.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        cx.call_super(recs, args, kwargs).await?;
        if vals.get("type").map(|v| value_eq(v, &v!("combo"))).unwrap_or(false) {
            // self.sudo().write({'taxes_id': [Command.clear()], 'supplier_taxes_id': [Command.clear()]})
            recs.sudo(true)
                .write(vals! {
                    "taxes_id": Value::from_vec([command(odoo_orm::commands::clear())]),
                    "supplier_taxes_id": Value::from_vec([command(odoo_orm::commands::clear())]),
                })
                .await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Price helpers (product.py:313-332)
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_list_price(self, price)` (product.py:313): get the product sales
    /// price from a public price based on taxes defined on the product.
    pub async fn _get_list_price(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let price: Value = p.get("price", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let taxes = recs.recs("taxes_id").await?;
        if taxes.is_empty() {
            // return super()._get_list_price(price)
            return cx.call_super(recs, args, kwargs).await;
        }
        let currency = recs.recs("currency_id").await?;
        let computed_price = call_object(
            &taxes,
            "compute_all",
            &[price.clone()],
            &vals! {"currency": rec_ids_value(&currency)?},
        )
        .await?;
        let total_included = computed_price.get("total_included").cloned().unwrap_or(Value::Bool(false));
        if value_eq(&price, &total_included) {
            // Tax is configured as price included
            return Ok(Ret::Value(total_included));
        }
        // calculate base from tax
        let included_computed_price = call_object(
            &taxes.with_context(vals! {"force_price_include": true}),
            "compute_all",
            &[price.clone()],
            &vals! {"currency": rec_ids_value(&currency)?},
        )
        .await?;
        let total_excluded = included_computed_price.get("total_excluded").cloned().unwrap_or(Value::Bool(false));
        Ok(Ret::Value(total_excluded))
    }
}

odoo_orm::method! {
    /// `_get_price_diff_account(self)` (product.py:328): the price difference
    /// account of the category, for standard-cost products.
    pub async fn _get_price_diff_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let cost_method = recs.get("cost_method").await?;
        if value_eq(&cost_method, &v!("standard")) {
            let account = recs.recs("categ_id").await?.get("property_price_difference_account_id").await?;
            return Ok(Ret::Records(recs.model("account.account").browse(ids_of_value(&account))));
        }
        Ok(Ret::Records(recs.model("account.account")))
    }
}
