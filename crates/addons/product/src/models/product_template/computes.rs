//! Port of `odoo/addons/product/models/product_template.py` lines 282-425
//! (unit product-mdl-product_template): the simple computes, the barcode
//! uniqueness checks and the currency computes of `ProductTemplate`.

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::fields_binary::binary_content;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::query::TableSQL;
use odoo_tools::image::is_image_size_above;
use odoo_tools::sql::{SQL, SqlArg};

use super::shared::{id_or_false, ids_of_value, into_value, rec_ids_value, ret_records, ret_value};

method! {
    /// `_compute_service_tracking(self)` (product_template.py:282),
    /// `@api.depends('type')`.
    pub(crate) async fn _compute_service_tracking(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.filtered(lambda product: product.type != 'service').service_tracking = 'no'`
        let not_service = recs
            .filtered(|product| {
                Box::pin(async move { Ok(!product.get("type").await?.py_eq(&Value::from("service"))) })
            })
            .await?;
        not_service.set("service_tracking", "no").await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_purchase_ok(self)` (product_template.py:285) — overwritten by
    /// the modules defining a purchase side; an empty body in this addon.
    pub(crate) async fn _compute_purchase_ok(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::None) // Python: `pass`
    }
}

method! {
    /// `_compute_product_document_count(self)` (product_template.py:288).
    pub(crate) async fn _compute_product_document_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            // Python: `template.product_document_count = template.env['product.document'].search_count(template._get_product_document_domain())`
            let domain = into_value(
                template.call("_get_product_document_domain", &[], &Object::new()).await?,
            );
            let count = template.model("product.document").search_count(&domain, None).await?;
            template.set("product_document_count", count).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_can_image_1024_be_zoomed(self)` (product_template.py:295),
    /// `@api.depends('image_1920', 'image_1024')`.
    pub(crate) async fn _compute_can_image_1024_be_zoomed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            // Python: `template.can_image_1024_be_zoomed = template.image_1920 and
            //          is_image_size_above(template.image_1920, template.image_1024)`
            let image_1920 = template.get("image_1920").await?;
            if !image_1920.is_truthy() {
                template.set("can_image_1024_be_zoomed", image_1920).await?;
            } else {
                let image_1024 = template.get("image_1024").await?;
                let source1 = binary_content(&image_1920)
                    .ok_or_else(|| OdooError::internal("image_1920 does not carry binary content"))?;
                let source2 = binary_content(&image_1024)
                    .ok_or_else(|| OdooError::internal("image_1024 does not carry binary content"))?;
                template.set("can_image_1024_be_zoomed", is_image_size_above(source1, source2)?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_has_configurable_attributes(self)` (product_template.py:306),
    /// `@api.depends('attribute_line_ids', 'attribute_line_ids.value_ids',
    /// 'attribute_line_ids.attribute_id.create_variant',
    /// 'attribute_line_ids.attribute_id.display_type',
    /// 'attribute_line_ids.value_ids.is_custom')`.
    ///
    /// A product is considered configurable if:
    /// - It has dynamic attributes
    /// - It has any attribute line with at least 2 attribute values configured
    /// - It has multi-checkbox display type
    /// - It has at least one custom attribute value
    pub(crate) async fn _compute_has_configurable_attributes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for product in recs.iter() {
            // Python: `product.has_configurable_attributes = (product.has_dynamic_attributes()
            //          or any(ptal._is_configurable() for ptal in product.attribute_line_ids))`
            let mut configurable = into_value(
                product.call("has_dynamic_attributes", &[], &Object::new()).await?,
            )
            .is_truthy();
            if !configurable {
                let lines = product.recs("attribute_line_ids").await?;
                for ptal in lines.iter() {
                    if into_value(ptal.call("_is_configurable", &[], &Object::new()).await?).is_truthy() {
                        configurable = true;
                        break;
                    }
                }
            }
            product.set("has_configurable_attributes", configurable).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_dynamically_created(self)` (product_template.py:322),
    /// `@api.depends('attribute_line_ids.attribute_id')`.
    pub(crate) async fn _compute_is_dynamically_created(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            // Python: `template.is_dynamically_created = any(line.attribute_id.create_variant == 'dynamic'
            //          for line in template.attribute_line_ids)`
            let lines = template.recs("attribute_line_ids").await?;
            let mut dynamic = false;
            for line in lines.iter() {
                let create_variant = line.recs("attribute_id").await?.get("create_variant").await?;
                if create_variant.py_eq(&Value::from("dynamic")) {
                    dynamic = true;
                    break;
                }
            }
            template.set("is_dynamically_created", dynamic).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_product_variant_id(self)` (product_template.py:330),
    /// `@api.depends('product_variant_ids')`.
    pub(crate) async fn _compute_product_variant_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for p in recs.iter() {
            // Python: `p.product_variant_id = p.product_variant_ids[:1].id`
            let variants = p.recs("product_variant_ids").await?;
            p.set("product_variant_id", super::shared::id_or_false(&variants.slice(0, Some(1)))?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_barcodes_by_company(self)` (product_template.py:334): the
    /// barcodes of ``self``, grouped per company — `groupby` keeps only
    /// consecutive records together.
    pub(crate) async fn _get_barcodes_by_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut result: Vec<Value> = Vec::new();
        let mut current_company: Option<Value> = None;
        let mut barcodes: Vec<Value> = Vec::new();
        for template in recs.iter() {
            let company_id = template.get("company_id").await?;
            let barcode = template.get("barcode").await?;
            let same_group = matches!(&current_company, Some(existing) if existing.py_eq(&company_id));
            if !same_group {
                if let Some(company) = current_company.take() {
                    result.push(Value::Tuple(vec![company, Value::from_vec(barcodes.drain(..))]));
                }
                current_company = Some(company_id);
            }
            // Python: `[t.barcode for t in templates if t.barcode]`
            if barcode.is_truthy() {
                barcodes.push(barcode);
            }
        }
        if let Some(company) = current_company {
            result.push(Value::Tuple(vec![company, Value::from_vec(barcodes)]));
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

method! {
    /// `_get_barcode_search_domain(self, barcodes_within_company, company_id)`
    /// (product_template.py:340).
    pub(crate) async fn _get_barcode_search_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let barcodes_within_company: Vec<Value> = p.get("barcodes_within_company", Vec::new())?;
        let company_id: Value = p.get("company_id", Value::Null)?;
        p.done()?;
        let mut domain = vec![Value::from_vec(vec![
            Value::from("barcode"),
            Value::from("in"),
            Value::from_vec(barcodes_within_company),
        ])];
        if company_id.is_truthy() {
            domain.push(Value::from_vec(vec![
                Value::from("company_id"),
                Value::from("in"),
                // Python: `(False, company_id)` — a tuple
                Value::Tuple(vec![Value::Bool(false), company_id]),
            ]));
        }
        Ok(Ret::Value(Value::from_vec(domain)))
    }
}

method! {
    /// `_check_duplicated_template_barcodes(self, barcodes_within_company,
    /// company_id)` (product_template.py:346): check that no two *templates*
    /// share the same barcode.
    pub(crate) async fn _check_duplicated_template_barcodes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let barcodes_within_company: Vec<Value> = p.get("barcodes_within_company", Vec::new())?;
        let company_id: Value = p.get("company_id", Value::Null)?;
        p.done()?;
        let domain = into_value(
            recs.call(
                "_get_barcode_search_domain",
                &[Value::from_vec(barcodes_within_company), company_id],
                &Object::new(),
            )
            .await?,
        );
        // Python: `templates_by_barcode = self.sudo()._read_group(domain, ['barcode'],
        //          ['id:recordset'], having=[('__count', '>', 1)])` — the
        // `id:recordset` aggregate crosses as an array of ids (contract §13).
        let having = vec![Value::from_vec(vec![
            Value::from("__count"),
            Value::from(">"),
            Value::from(1),
        ])];
        let templates_by_barcode = recs
            .sudo(true)
            ._read_group(
                &domain,
                &["barcode".to_string()],
                &["id:recordset".to_string()],
                &having,
                0,
                None,
                None,
            )
            .await?;
        let mut error_strings: Vec<String> = Vec::new();
        for row in templates_by_barcode {
            let Some(parts) = row.as_slice() else { continue };
            let (Some(barcode), Some(duplicate_ids)) = (parts.first(), parts.get(1)) else { continue };
            let duplicate_templates = recs.browse(ids_of_value(duplicate_ids));
            // Python: `((duplicate_templates - self) or duplicate_templates)._filtered_access('read')`
            let without_self = duplicate_templates.difference(recs)?;
            let to_report = if without_self.is_empty() { &duplicate_templates } else { &without_self };
            let filtered = ret_records(
                to_report.call("_filtered_access", &[v!("read")], &Object::new()).await?,
                to_report,
                "_filtered_access",
            )?;
            // Python evaluates `self.env['product.product']` here, in the loop —
            // the port keeps the lookup lazy for the same KeyError behaviour.
            let product_product = recs.model("product.product");
            let error_string = ret_value(
                product_product
                    .call(
                        "_build_duplicate_barcode_error_string",
                        &[barcode.clone(), rec_ids_value(&filtered)?],
                        &Object::new(),
                    )
                    .await?,
                "product.product._build_duplicate_barcode_error_string",
            )?;
            error_strings.push(error_string.to_string());
        }
        let mut duplicates_as_str = error_strings.join("\n");
        if !duplicates_as_str.is_empty() {
            // Python: `duplicates_as_str += "\n\n" + self.env['product.product']._build_duplicate_barcode_error_note()`
            let note = ret_value(
                recs.model("product.product")
                    .call("_build_duplicate_barcode_error_note", &[], &Object::new())
                    .await?,
                "product.product._build_duplicate_barcode_error_note",
            )?;
            duplicates_as_str = format!("{duplicates_as_str}\n\n{}", note.to_string());
            // Python: `raise ValidationError(_("Barcode(s) already assigned:\n\n%s", duplicates_as_str))`
            return Err(OdooError::validation(format!(
                "Barcode(s) already assigned:\n\n{duplicates_as_str}"
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_duplicated_variant_barcodes(self, barcodes_within_company,
    /// company_id)` (product_template.py:364): check that no *variant* shares
    /// this template's barcode, unless it is the template's own mirrored
    /// variant.
    ///
    /// Only the mirrored variant of a *single-variant* template is excluded:
    /// that's the one case where `barcode` is intentionally identical on both
    /// records, kept in sync by `_compute_barcode`/`_set_barcode`. As soon as
    /// a template has several variants, its `barcode` is independent,
    /// manually-set data, so one of its own variants sharing that barcode is a
    /// genuine duplicate and must still be reported.
    pub(crate) async fn _check_duplicated_variant_barcodes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let barcodes_within_company: Vec<Value> = p.get("barcodes_within_company", Vec::new())?;
        let company_id: Value = p.get("company_id", Value::Null)?;
        p.done()?;
        let domain_expr = into_value(
            recs.call(
                "_get_barcode_search_domain",
                &[Value::from_vec(barcodes_within_company), company_id],
                &Object::new(),
            )
            .await?,
        );
        let mut domain = Domain::new(&domain_expr)?;
        // Python: `mirrored_variant_ids = self.filtered(lambda template:
        //          len(template.product_variant_ids) == 1).product_variant_id.ids`
        let mirrored = recs
            .filtered(|template| {
                Box::pin(async move {
                    let variants = template.recs("product_variant_ids").await?;
                    Ok(variants.len() == 1)
                })
            })
            .await?
            .recs("product_variant_id")
            .await?;
        let mirrored_ids: Vec<Value> = mirrored.ids().iter().map(Id::to_value).collect();
        domain = domain.and_(Domain::condition("id", "not in", Value::from_vec(mirrored_ids)));
        let domain_value = Value::from_vec(domain.iter_legacy());
        // Python: `variants_by_barcode = self.env['product.product'].sudo()._read_group(domain,
        //          ['barcode'], ['id:recordset'])`
        let variants_by_barcode = recs
            .model("product.product")
            .sudo(true)
            ._read_group(
                &domain_value,
                &["barcode".to_string()],
                &["id:recordset".to_string()],
                &[],
                0,
                None,
                None,
            )
            .await?;
        let mut error_strings: Vec<String> = Vec::new();
        for row in variants_by_barcode {
            let Some(parts) = row.as_slice() else { continue };
            let (Some(barcode), Some(duplicate_ids)) = (parts.first(), parts.get(1)) else { continue };
            let duplicate_variants = recs.browse(ids_of_value(duplicate_ids));
            // Python: `duplicate_variants._filtered_access('read')`
            let filtered = ret_records(
                duplicate_variants.call("_filtered_access", &[v!("read")], &Object::new()).await?,
                &duplicate_variants,
                "_filtered_access",
            )?;
            // Python evaluates `self.env['product.product']` here, in the loop.
            let product_product = recs.model("product.product");
            let error_string = ret_value(
                product_product
                    .call(
                        "_build_duplicate_barcode_error_string",
                        &[barcode.clone(), rec_ids_value(&filtered)?],
                        &Object::new(),
                    )
                    .await?,
                "product.product._build_duplicate_barcode_error_string",
            )?;
            error_strings.push(error_string.to_string());
        }
        let mut duplicates_as_str = error_strings.join("\n");
        if !duplicates_as_str.is_empty() {
            let note = ret_value(
                recs.model("product.product")
                    .call("_build_duplicate_barcode_error_note", &[], &Object::new())
                    .await?,
                "product.product._build_duplicate_barcode_error_note",
            )?;
            duplicates_as_str = format!("{duplicates_as_str}\n\n{}", note.to_string());
            return Err(OdooError::validation(format!(
                "Barcode(s) already assigned:\n\n{duplicates_as_str}"
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_barcode_uniqueness(self)` (product_template.py:393): called
    /// explicitly from create()/write() when 'barcode' or 'company_id' is
    /// touched.
    pub(crate) async fn _check_barcode_uniqueness(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self.env.context.get('skip_barcode_uniqueness_check'): return`
        if recs
            .env()
            .context()
            .get("skip_barcode_uniqueness_check")
            .is_some_and(Value::is_truthy)
        {
            return Ok(Ret::None);
        }
        // Python: `self_ctx = self.with_context(skip_preprocess_gs1=True, skip_barcode_uniqueness_check=True)`
        let self_ctx = recs.with_context(vals! {"skip_preprocess_gs1": true, "skip_barcode_uniqueness_check": true});
        // Barcodes should only be unique within a company
        self_ctx.flush_model(None).await?;
        self_ctx.model("product.product").flush_model(None).await?;
        // Python: `for company_id, barcodes_within_company in self_ctx._get_barcodes_by_company():`
        let groups = ret_value(
            self_ctx.call("_get_barcodes_by_company", &[], &Object::new()).await?,
            "_get_barcodes_by_company",
        )?;
        for row in Vec::<Value>::from_value(&groups)? {
            let Some(parts) = row.as_slice() else { continue };
            let (Some(company_id), Some(barcodes_within_company)) = (parts.first(), parts.get(1)) else {
                continue;
            };
            self_ctx
                .call(
                    "_check_duplicated_template_barcodes",
                    &[barcodes_within_company.clone(), company_id.clone()],
                    &Object::new(),
                )
                .await?;
            self_ctx
                .call(
                    "_check_duplicated_variant_barcodes",
                    &[barcodes_within_company.clone(), company_id.clone()],
                    &Object::new(),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_currency_id(self)` (product_template.py:408),
    /// `@api.depends('company_id')`.
    pub(crate) async fn _compute_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `main_company = self.env['res.company']._get_main_company()`
        let main_company = ret_records(
            recs.model("res.company").call("_get_main_company", &[], &Object::new()).await?,
            &recs.model("res.company"),
            "res.company._get_main_company",
        )?;
        let main_currency_id = id_or_false(&main_company.recs("currency_id").await?)?;
        for template in recs.iter() {
            // Python: `template.currency_id = template.company_id.sudo().currency_id.id
            //          or main_company.currency_id.id`
            let company = template.recs("company_id").await?.sudo(true);
            let mut currency_id = id_or_false(&company.recs("currency_id").await?)?;
            if !currency_id.is_truthy() {
                currency_id = main_currency_id.clone();
            }
            template.set("currency_id", currency_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sql_currency_id(self, table)` (product_template.py:413) — the
    /// `compute_sql` of `currency_id`: it receives the table as a token
    /// (contract §11) and returns the `[sql, params]` pair.
    pub(crate) async fn _compute_sql_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table = TableSQL::from_token(&p.get::<Value>("table", Value::Null)?)?;
        p.done()?;
        // Python: `main_company = self.env['res.company']._get_main_company()`
        let main_company = ret_records(
            recs.model("res.company").call("_get_main_company", &[], &Object::new()).await?,
            &recs.model("res.company"),
            "res.company._get_main_company",
        )?;
        // Python: `SQL("COALESCE(%s, %s)", table.company_id.currency_id, main_company.currency_id.id)`
        let company_currency = table.get_path_sql("company_id.currency_id").await?;
        let main_currency_id = main_company.get("currency_id").await?;
        let sql = SQL::format("COALESCE(%s, %s)", [SqlArg::Sql(company_currency), SqlArg::Value(main_currency_id)])?;
        let (code, params) = sql.sql_tuple();
        Ok(Ret::Value(Value::from_vec(vec![Value::from(code), Value::from_vec(params)])))
    }
}

method! {
    /// `_compute_cost_currency_id(self)` (product_template.py:419),
    /// `@api.depends('company_id')`, `@api.depends_context('company')`.
    pub(crate) async fn _compute_cost_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `env_currency_id = self.env.company.currency_id.id`
        let env_currency_id = id_or_false(&recs.env().company().await?.recs("currency_id").await?)?;
        for template in recs.iter() {
            // Python: `template.cost_currency_id = template.company_id.sudo().currency_id.id
            //          or env_currency_id`
            let company = template.recs("company_id").await?.sudo(true);
            let mut currency_id = id_or_false(&company.recs("currency_id").await?)?;
            if !currency_id.is_truthy() {
                currency_id = env_currency_id.clone();
            }
            template.set("cost_currency_id", currency_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sql_cost_currency_id(self, table)` (product_template.py:424) —
    /// the `compute_sql` of `cost_currency_id`.
    pub(crate) async fn _compute_sql_cost_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table = TableSQL::from_token(&p.get::<Value>("table", Value::Null)?)?;
        p.done()?;
        // Python: `SQL("COALESCE(%s, %s)", table.company_id.currency_id, self.env.company.currency_id.id)`
        let company_currency = table.get_path_sql("company_id.currency_id").await?;
        let env_currency_id = recs.env().company().await?.get("currency_id").await?;
        let sql = SQL::format("COALESCE(%s, %s)", [SqlArg::Sql(company_currency), SqlArg::Value(env_currency_id)])?;
        let (code, params) = sql.sql_tuple();
        Ok(Ret::Value(Value::from_vec(vec![Value::from(code), Value::from_vec(params)])))
    }
}
