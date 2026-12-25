//! Port of the barcode machinery of
//! `odoo/addons/product/models/product_product.py` (unit
//! product-mdl-product_product): the GS1 uniqueness checks between
//! products, templates and packagings (product_product.py:334-451,
//! :658-664).

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

use crate::product_product::{model_ids_value, rec_ids_value, records_of_model_ids_value, ret_records_or_ids, ret_value};

method! {
    /// `_get_barcodes_by_company(self)` (product_product.py:334).
    pub async fn _get_barcodes_by_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `groupby(self, lambda p: p.company_id.id)` — consecutive
        // grouping, no sort
        let mut groups: Vec<Value> = Vec::new();
        let mut current: Option<(Value, Vec<Value>)> = None;
        for product in recs.iter() {
            // Python: `p.company_id.id` — the id of the company (or the falsy
            // empty m2o)
            let company_id = product.recs("company_id").await?.get("id").await?;
            let barcode = product.get("barcode").await?;
            match &mut current {
                Some((key, barcodes)) if key.py_eq(&company_id) => {
                    if barcode.is_truthy() {
                        barcodes.push(barcode);
                    }
                }
                _ => {
                    if let Some((company_id, barcodes)) = current.take() {
                        groups.push(Value::Tuple(vec![company_id, Value::from_vec(barcodes)]));
                    }
                    let barcodes = if barcode.is_truthy() { vec![barcode] } else { Vec::new() };
                    current = Some((company_id, barcodes));
                }
            }
        }
        if let Some((company_id, barcodes)) = current {
            groups.push(Value::Tuple(vec![company_id, Value::from_vec(barcodes)]));
        }
        Ok(Ret::Value(Value::from_vec(groups)))
    }
}

method! {
    /// `_get_barcode_search_domain(self, barcodes_within_company, company_id)`
    /// (product_product.py:340).
    pub async fn _get_barcode_search_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let barcodes_within_company: Value = p.get("barcodes_within_company", Value::Null)?;
        let company_id: Value = p.get("company_id", Value::Null)?;
        p.done()?;
        let mut domain = vec![v!(["barcode", "in", barcodes_within_company])];
        // Python: `if company_id:`
        if company_id.is_truthy() {
            domain.push(v!(["company_id", "in", Value::Tuple(vec![Value::Bool(false), company_id])]));
        }
        Ok(Ret::Value(Value::from_vec(domain)))
    }
}

method! {
    /// `_build_duplicate_barcode_error_string(self, barcode, duplicate_products)`
    /// (product_product.py:346): returns a single line for one duplicated
    /// barcode. Override to customise the message.
    ///
    /// When the duplicate is a *variant* with a distinguishing attribute
    /// combination (e.g. "Ariel"), the product name and variant name are
    /// shown as separate labelled parts. When it's a *template*, or a variant
    /// without a combination to distinguish, only the plain product name is
    /// shown.
    ///
    /// The Python passes the recordset itself; the port carries it as the
    /// `{"model": <name>, "ids": [...]}` object (its model decides the
    /// branch, like `duplicate_products._name`).
    pub async fn _build_duplicate_barcode_error_string(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let barcode: Value = p.get("barcode", Value::Null)?;
        let duplicate_products: Value = p.get("duplicate_products", Value::Null)?;
        p.done()?;
        let duplicate_products = records_of_model_ids_value(recs, &duplicate_products)?;
        let mut product_list: Vec<Value> = Vec::new();
        if duplicate_products.model_name() == "product.product" {
            for product in duplicate_products.iter() {
                // Python: `variant_name = product.product_template_attribute_value_ids._get_combination_name()`
                let variant_name = ret_value(
                    product
                        .recs("product_template_attribute_value_ids")
                        .await?
                        .call("_get_combination_name", &[], &Object::new())
                        .await?,
                    "product.template.attribute.value._get_combination_name",
                )?;
                if variant_name.is_truthy() {
                    let product_name = product.recs("product_tmpl_id").await?.get("name").await?.to_string();
                    product_list.push(Value::from(format!(
                        "product: {product_name} with variant: {}",
                        variant_name.to_string()
                    )));
                } else {
                    // Python: `_("product: %(product_name)s", product_name=product.name)`
                    // — `name` is delegated to the template
                    let product_name = product.get("name").await?.to_string();
                    product_list.push(Value::from(format!("product: {product_name}")));
                }
            }
        } else {
            for product in duplicate_products.iter() {
                // Python: `_("product: %(name)s", name=product.name)`
                let name = product.get("name").await?.to_string();
                product_list.push(Value::from(format!("product: {name}")));
            }
        }
        // Python: `_("product: %(product_name)s with variant: %(variant_name)s")`
        // interpolates the list with `%s`, i.e. Python's `str(list)` shape
        let product_list = Value::from_vec(product_list).py_repr();
        // Python: `_("- Barcode \"%(barcode)s\" already assigned to %(product_list)s")`
        Ok(Ret::Value(Value::from(format!(
            "- Barcode \"{}\" already assigned to {product_list}",
            barcode.to_string()
        ))))
    }
}

method! {
    /// `_build_duplicate_barcode_error_note(self)` (product_product.py:377):
    /// returns a note appended once at the end of the error. Override to
    /// customise or remove it.
    pub async fn _build_duplicate_barcode_error_note(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!("Note: Some products may be hidden due to access restrictions.")))
    }
}

method! {
    /// `_check_duplicated_product_barcodes(self, barcodes_within_company, company_id)`
    /// (product_product.py:381).
    pub async fn _check_duplicated_product_barcodes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let barcodes_within_company: Value = p.get("barcodes_within_company", Value::Null)?;
        let company_id: Value = p.get("company_id", Value::Null)?;
        p.done()?;
        // Python: `domain = self._get_barcode_search_domain(barcodes_within_company, company_id)`
        let domain = ret_value(
            recs.call("_get_barcode_search_domain", &[barcodes_within_company, company_id], &Object::new()).await?,
            "product.product._get_barcode_search_domain",
        )?;
        // Python: `products_by_barcode = self.sudo()._read_group(
        //     domain, ['barcode'], ['id:recordset'], having=[('__count', '>', 1)])`
        let products_by_barcode = ret_value(
            recs.sudo(true)
                .call(
                    "_read_group",
                    &[domain, v!(["barcode"]), v!(["id:recordset"])],
                    &vals! {"having": v!([v!(["__count", ">", 1])])},
                )
                .await?,
            "product.product._read_group",
        )?;
        // a row is a `(barcode, ids)` tuple; the `:recordset` aggregate
        // crosses as the list of the product ids (contract §13)
        let mut duplicates: Vec<Value> = Vec::new();
        for row in products_by_barcode.as_slice().unwrap_or_default() {
            let parts = row.as_slice().unwrap_or_default();
            let Some(barcode) = parts.first().cloned() else { continue };
            let duplicate_ids = parts.get(1).cloned().unwrap_or(Value::Bool(false));
            // Python: `((duplicate_products - self) or duplicate_products)._filtered_access('read')`
            let duplicate_products = recs.env().model("product.product").browse(
                crate::product_product::db_ids_of_value(&duplicate_ids).into_iter().map(Id::Db).collect::<Vec<_>>(),
            );
            let difference = duplicate_products.difference(recs)?;
            let filtered = ret_records_or_ids(
                (if difference.is_empty() { duplicate_products.clone() } else { difference })
                    .call("_filtered_access", &[v!("read")], &Object::new())
                    .await?,
                recs,
                "product.product._filtered_access",
            )?;
            // Python: `self._build_duplicate_barcode_error_string(barcode, filtered)`
            duplicates.push(ret_value(
                recs.call(
                    "_build_duplicate_barcode_error_string",
                    &[barcode, model_ids_value(&filtered)?],
                    &Object::new(),
                )
                .await?,
                "product.product._build_duplicate_barcode_error_string",
            )?);
        }
        // Python: `duplicates_as_str = "\n".join(...)`
        let duplicates_as_str = duplicates
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        if !duplicates_as_str.is_empty() {
            // Python: `duplicates_as_str += "\n\n" + self._build_duplicate_barcode_error_note()`
            let note = ret_value(
                recs.call("_build_duplicate_barcode_error_note", &[], &Object::new()).await?,
                "product.product._build_duplicate_barcode_error_note",
            )?
            .to_string();
            let duplicates_as_str = format!("{duplicates_as_str}\n\n{note}");
            // Python: `raise ValidationError(_("Barcode(s) already assigned:\n\n%s", duplicates_as_str))`
            return Err(OdooError::validation(format!("Barcode(s) already assigned:\n\n{duplicates_as_str}")));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_duplicated_template_barcodes(self, barcodes_within_company, company_id)`
    /// (product_product.py:396): check that no *template* shares this
    /// variant's barcode, unless it is the variant's own template mirroring
    /// it.
    ///
    /// Only a template that has exactly this one variant is excluded: that's
    /// the one case where `barcode` is intentionally identical on both
    /// records, kept in sync by `product.template._compute_barcode`/
    /// `_set_barcode`. As soon as the template has several variants, its
    /// `barcode` is independent, manually-set data, so this variant sharing
    /// that barcode is a genuine duplicate and must still be reported.
    pub async fn _check_duplicated_template_barcodes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let barcodes_within_company: Value = p.get("barcodes_within_company", Value::Null)?;
        let company_id: Value = p.get("company_id", Value::Null)?;
        p.done()?;
        // Python: `domain = Domain(self._get_barcode_search_domain(barcodes_within_company, company_id))`
        let domain = Domain::new(&ret_value(
            recs.call("_get_barcode_search_domain", &[barcodes_within_company, company_id], &Object::new()).await?,
            "product.product._get_barcode_search_domain",
        )?)?;
        // Python: `mirrored_template_ids = self.product_tmpl_id.filtered(
        //     lambda template: len(template.product_variant_ids) == 1).ids`
        let templates = recs.recs("product_tmpl_id").await?;
        let mirrored = templates
            .filtered(|template| {
                Box::pin(async move { Ok(template.recs("product_variant_ids").await?.len() == 1) })
            })
            .await?;
        let mirrored_ids = Value::from_vec(mirrored.int_ids()?.into_iter().map(Value::Int).collect::<Vec<Value>>());
        // Python: `domain &= Domain('id', 'not in', mirrored_template_ids)`
        let domain = domain.and_(Domain::condition("id", "not in", mirrored_ids));
        // Python: `templates_by_barcode = self.env['product.template'].sudo()._read_group(
        //     domain, ['barcode'], ['id:recordset'])`
        let templates_by_barcode = ret_value(
            recs
                .model("product.template")
                .sudo(true)
                .call(
                    "_read_group",
                    &[Value::from_vec(domain.iter_legacy()), v!(["barcode"]), v!(["id:recordset"])],
                    &Object::new(),
                )
                .await?,
            "product.template._read_group",
        )?;
        let mut duplicates: Vec<Value> = Vec::new();
        for row in templates_by_barcode.as_slice().unwrap_or_default() {
            let parts = row.as_slice().unwrap_or_default();
            let Some(barcode) = parts.first().cloned() else { continue };
            let template_ids = parts.get(1).cloned().unwrap_or(Value::Bool(false));
            // Python: `duplicate_templates._filtered_access('read')`
            let duplicate_templates = recs.env().model("product.template").browse(
                crate::product_product::db_ids_of_value(&template_ids).into_iter().map(Id::Db).collect::<Vec<_>>(),
            );
            let filtered = ret_records_or_ids(
                duplicate_templates.call("_filtered_access", &[v!("read")], &Object::new()).await?,
                recs,
                "product.template._filtered_access",
            )?;
            duplicates.push(ret_value(
                recs.call(
                    "_build_duplicate_barcode_error_string",
                    &[barcode, model_ids_value(&filtered)?],
                    &Object::new(),
                )
                .await?,
                "product.product._build_duplicate_barcode_error_string",
            )?);
        }
        let duplicates_as_str = duplicates.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        if !duplicates_as_str.is_empty() {
            let note = ret_value(
                recs.call("_build_duplicate_barcode_error_note", &[], &Object::new()).await?,
                "product.product._build_duplicate_barcode_error_note",
            )?
            .to_string();
            let duplicates_as_str = format!("{duplicates_as_str}\n\n{note}");
            return Err(OdooError::validation(format!("Barcode(s) already assigned:\n\n{duplicates_as_str}")));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_duplicated_packaging_barcodes(self, barcodes_within_company, company_id)`
    /// (product_product.py:425).
    pub async fn _check_duplicated_packaging_barcodes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let barcodes_within_company: Value = p.get("barcodes_within_company", Value::Null)?;
        let company_id: Value = p.get("company_id", Value::Null)?;
        p.done()?;
        // Python: `packaging_domain = self._get_barcode_search_domain(
        //     barcodes_within_company, company_id)`
        let packaging_domain = ret_value(
            recs.call("_get_barcode_search_domain", &[barcodes_within_company, company_id], &Object::new()).await?,
            "product.product._get_barcode_search_domain",
        )?;
        // Python: `if self.env['product.uom'].sudo().search_count(packaging_domain, limit=1):`
        let count = recs
            .model("product.uom")
            .sudo(true)
            .search_count(&packaging_domain, Some(1))
            .await?;
        if count > 0 {
            // Python: `raise ValidationError(_("A packaging already uses the barcode"))`
            return Err(OdooError::validation("A packaging already uses the barcode"));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_barcode_uniqueness(self)` (product_product.py:430): with GS1
    /// nomenclature, products and packagings use the same pattern. Therefore,
    /// we need to ensure the uniqueness between products' barcodes and
    /// packagings' ones.
    pub async fn _check_barcode_uniqueness(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self.env.context.get('skip_barcode_uniqueness_check'): return`
        if recs.env().context().get("skip_barcode_uniqueness_check").map(Value::is_truthy).unwrap_or(false) {
            return Ok(Ret::None);
        }
        // Barcodes should only be unique within a company
        // Python: `self_ctx = self.with_context(skip_preprocess_gs1=True, skip_barcode_uniqueness_check=True)`
        let self_ctx = recs.with_context(vals! {"skip_preprocess_gs1": true, "skip_barcode_uniqueness_check": true});
        self_ctx.flush_model(None).await?;
        self_ctx.model("product.template").flush_model(None).await?;
        // Python: `for company_id, barcodes_within_company in self_ctx._get_barcodes_by_company():`
        let groups = ret_value(
            self_ctx.call("_get_barcodes_by_company", &[], &Object::new()).await?,
            "product.product._get_barcodes_by_company",
        )?;
        for group in groups.as_slice().unwrap_or_default() {
            let parts = group.as_slice().unwrap_or_default();
            let company_id = parts.first().cloned().unwrap_or(Value::Bool(false));
            let barcodes = parts.get(1).cloned().unwrap_or(Value::Bool(false));
            self_ctx.call("_check_duplicated_product_barcodes", &[barcodes.clone(), company_id.clone()], &Object::new()).await?;
            self_ctx.call("_check_duplicated_template_barcodes", &[barcodes.clone(), company_id.clone()], &Object::new()).await?;
            self_ctx.call("_check_duplicated_packaging_barcodes", &[barcodes, company_id], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_company_id(self)` (product_product.py:445),
    /// `@api.constrains('company_id')`.
    pub async fn _check_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `combo_items = self.env['product.combo.item'].sudo().search(
        //     [('product_id', 'in', self.ids)])`
        let combo_items = recs
            .model("product.combo.item")
            .sudo(true)
            .search(&v!([v!(["product_id", "in", rec_ids_value(recs)?])]), 0, None, None)
            .await?;
        // Python: `combo_items._check_company(fnames=['product_id'])`
        combo_items.call("_check_company", &[], &vals! {"fnames": v!(["product_id"])}).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_check_base_unit_count(self)` (product_product.py:658),
    /// `@api.constrains('base_unit_count')`.
    pub async fn _check_base_unit_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if any(product.base_unit_count < 0 for product in self):`
        let mut any_negative = false;
        for product in recs.iter() {
            if product.get("base_unit_count").await?.to_f64().unwrap_or(0.0) < 0.0 {
                any_negative = true;
                break;
            }
        }
        if any_negative {
            // Python: `raise ValidationError(_("The value of Base Unit Count must be greater than 0."
            //     " Use 0 to hide the price per unit on this product."))`
            return Err(OdooError::validation(
                "The value of Base Unit Count must be greater than 0. Use 0 to hide the price per unit on this product.",
            ));
        }
        Ok(Ret::None)
    }
}

// keep the helper imports honest for this module
