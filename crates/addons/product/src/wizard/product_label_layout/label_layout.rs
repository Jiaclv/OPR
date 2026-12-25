//! Port of `odoo/addons/product/wizard/product_label_layout.py` (unit
//! product-wiz-product_label_layout): `ProductLabelLayout` — the wizard
//! choosing the sheet layout to print the product labels.

use std::io::Read;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

use super::shared::{ids_of_value, rec_ids_value, ret_bool, ret_records, ret_value};

/// `class ProductLabelLayout(models.TransientModel)` (product_label_layout.py:8).
pub struct ProductLabelLayout;

/// One entry of the list `_get_label_requests` returns in Python (a dict with
/// a recordset in it); the internal helpers of this unit carry it as a struct
/// (a `Value` cannot hold a recordset, contract §14).
pub(crate) struct LabelRequest {
    /// `'product'`
    pub product: Records,
    /// `'barcode_value'`
    pub barcode_value: Value,
    /// `'copies'`
    pub copies: i64,
    /// `'packaging'`
    pub packaging: Records,
}

/// The recordset a dynamic-call value stands for. The comodel of the wizard's
/// `product` parameters is polymorphic (a `product.product` or a
/// `product.template`), so the value may carry the model name: the object
/// `{"model": <name>, "ids": [...]}` (the convention of the port for a
/// polymorphic recordset parameter); a bare id / id list browses on
/// ``default_model``.
pub(crate) fn records_of_value(recs: &Records, value: &Value, default_model: &str) -> Records {
    if let Some(object) = value.as_object() {
        if let Some(model) = object.get("model").and_then(Value::as_str) {
            let ids = object.get("ids").cloned().unwrap_or(Value::Null);
            return recs.env().model(model).browse(ids_of_value(&ids));
        }
    }
    recs.env().model(default_model).browse(ids_of_value(value))
}

/// The `Value` a recordset parameter crosses a dynamic call with: the object
/// `{"model": <name>, "ids": [...]}` for the polymorphic `product` parameters
/// of this wizard, `False` for an empty recordset.
pub(crate) fn polymorphic_value(recs: &Records) -> OdooResult<Value> {
    if recs.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(vals! {
        "model": recs.model_name(),
        "ids": rec_ids_value(recs)?,
    }.into())
}

impl ModelDef for ProductLabelLayout {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("product.label.layout")                   // _name
            .description("Choose the sheet layout to print the labels") // _description
            .transient()                                          // models.TransientModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::selection(
                "barcode_format",
                SelectionSpec::Static(vec![
                    ("barcode".into(), "Barcode 1D".into()),
                    ("qr".into(), "QR Code".into()),
                ]),
            )
            .string("Type")
            .default(v!("barcode")),
            FieldDef::selection(
                "print_format",
                SelectionSpec::Static(vec![
                    ("dymo".into(), "Dymo".into()),
                    ("2x7".into(), "2 x 7".into()),
                    ("4x7".into(), "4 x 7".into()),
                    ("4x12".into(), "4 x 12".into()),
                    ("zpl".into(), "ZPL Labels".into()),
                ]),
            )
            .string("Format")
            .default(v!("2x7"))
            .required(true),
            FieldDef::selection(
                "zpl_template",
                SelectionSpec::Static(vec![
                    ("normal".into(), "Normal (2.25\" x 1.25\")".into()),
                    ("small".into(), "Small (1.25\" x 1.00\")".into()),
                    ("alternative".into(), "Alternative (2.00\" x 1.00\")".into()),
                    ("jewelry".into(), "Jewelry (2.20\" x 0.50\")".into()),
                ]),
            )
            .string("ZPL Template")
            .default(v!("normal"))
            .required(true),
            FieldDef::image("zpl_preview")
                .string("ZPL Preview")
                .readonly(true)
                .default("_get_zpl_label_placeholder"),
            FieldDef::boolean("with_price").string("Print With Price").default(v!(true)),
            FieldDef::integer("custom_quantity").string("Copies").default(v!(1)).required(true),
            FieldDef::many2many("product_ids", "product.product", "", "", ""),
            FieldDef::many2many("product_tmpl_ids", "product.template", "", "", ""),
            FieldDef::many2many("product_uom_ids", "product.uom", "", "", ""),
            FieldDef::many2many("available_packaging_ids", "uom.uom", "", "", "")
                .compute("_compute_available_packaging_ids"),
            FieldDef::many2one("packaging_id", "uom.uom")
                .string("Packaging")
                .domain("[('id', 'in', available_packaging_ids)]"),
            FieldDef::html("extra_html").string("Extra Content").default(v!("")),
            FieldDef::integer("rows").compute("_compute_dimensions"),
            FieldDef::integer("columns").compute("_compute_dimensions"),
            FieldDef::many2one("pricelist_id", "product.pricelist").string("Pricelist"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_get_zpl_label_placeholder", _get_zpl_label_placeholder).model(),
            Method::new("_get_available_packagings", _get_available_packagings),
            // @api.depends('product_ids', 'product_tmpl_ids', 'product_uom_ids')
            Method::new(
                "_compute_available_packaging_ids",
                _compute_available_packaging_ids,
            )
            .depends(&["product_ids", "product_tmpl_ids", "product_uom_ids"]),
            // @api.depends('print_format')
            Method::new("_compute_dimensions", _compute_dimensions).depends(&["print_format"]),
            Method::new("_get_label_template_xml_id", _get_label_template_xml_id),
            Method::new("_get_report_xml_id", _get_report_xml_id),
            Method::new("_get_packaging_barcode", _get_packaging_barcode),
            Method::new("_get_label_requests", _get_label_requests),
            Method::new("_prepare_label_values", _prepare_label_values),
            Method::new("_prepare_report_data", _prepare_report_data),
            Method::new("_save_user_defaults", _save_user_defaults),
            Method::new("process", process),
        ]
    }
}

method! {
    /// `_get_zpl_label_placeholder(self)` (product_label_layout.py:13),
    /// `@api.model`: the bytes of the placeholder image shown before the first
    /// preview.
    ///
    /// - returns: the raw PNG bytes (the Python `BinaryBytes`, the binary form
    ///   of a `Value`)
    async fn _get_zpl_label_placeholder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `with file_open('product/static/img/zpl_label_placeholder.png', 'rb') as f:
        //          return BinaryBytes(f.read())`
        let mut file = odoo_tools::misc::file_open(
            "product/static/img/zpl_label_placeholder.png",
            "rb",
            &[],
            &[],
        )?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|e| OdooError::internal(format!("cannot read the zpl label placeholder: {e}")))?;
        Ok(Ret::Value(Value::binary(bytes)))
    }
}

/// The body of `_get_available_packagings` (product_label_layout.py:51): the
/// uoms the labels may be printed in — the default packaging of the context,
/// the available uoms and the vendor uoms of the selected products (or
/// templates), and the uoms of their finished-product BoMs.
async fn available_packagings(recs: &Records) -> OdooResult<Records> {
    recs.ensure_one()?;
    let uom_model = recs.model("uom.uom");
    // Python: `default_packaging = self.env['uom.uom'].browse(self.env.context.get('default_packaging_id'))`
    let default_packaging_value = recs.env().context().get("default_packaging_id").cloned().unwrap_or(Value::Null);
    let default_packaging = uom_model.browse(ids_of_value(&default_packaging_value));
    // Python: `products = self.product_ids | self.product_uom_ids.product_id`
    let products = recs
        .recs("product_ids")
        .await?
        .union_one(&recs.recs("product_uom_ids").await?.recs("product_id").await?)?;
    // Python: `templates = self.product_tmpl_ids | products.product_tmpl_id`
    let templates = recs
        .recs("product_tmpl_ids")
        .await?
        .union_one(&products.recs("product_tmpl_id").await?)?;
    // Python: `template_products = products or templates.product_variant_ids`
    let template_products = if !products.is_empty() {
        products.clone()
    } else {
        templates.recs("product_variant_ids").await?
    };

    // Python: `packagings = default_packaging`
    let mut packagings = default_packaging;
    if !products.is_empty() {
        for product in products.iter() {
            // Python: `seller_uom = product.seller_ids.filtered(lambda seller:
            //          not seller.product_id or seller.product_id == product).uom_id`
            let sellers = product.recs("seller_ids").await?;
            let seller_uom = sellers
                .filtered(|seller| {
                    let product = product.clone();
                    Box::pin(async move {
                        let seller_product = seller.recs("product_id").await?;
                        Ok(seller_product.is_empty() || seller_product.ids() == product.ids())
                    })
                })
                .await?
                .recs("uom_id")
                .await?;
            // Python: `packagings |= product._get_available_uoms() | seller_uom`
            let available = ret_records(
                product.call("_get_available_uoms", &[], &Object::new()).await?,
                &uom_model,
                "product._get_available_uoms",
            )?;
            packagings = packagings.union_one(&available)?.union_one(&seller_uom)?;
        }
    } else {
        for template in templates.iter() {
            // Python: `packagings |= template._get_available_uoms() | template.seller_ids.uom_id`
            let available = ret_records(
                template.call("_get_available_uoms", &[], &Object::new()).await?,
                &uom_model,
                "product.template._get_available_uoms",
            )?;
            let seller_uom = template.recs("seller_ids").await?.recs("uom_id").await?;
            packagings = packagings.union_one(&available)?.union_one(&seller_uom)?;
        }
    }

    // Python: `Bom = self.env.get('mrp.bom')` — `Environment` is a Mapping of
    // model names: `env.get(key)` is the empty recordset when the model is
    // installed and `None` otherwise.
    let bom = recs.env().try_model("mrp.bom").ok();
    if let Some(bom) = bom.filter(|_| !templates.is_empty()) {
        // Python: `finished_product_boms = Bom.search([
        //          '|', ('product_id', 'in', template_products.ids),
        //          '&', ('product_id', '=', False), ('product_tmpl_id', 'in', templates.ids)])`
        let template_product_ids = template_products.int_ids()?;
        let template_ids = templates.int_ids()?;
        let ids_value = |ids: &[i64]| Value::from_vec(ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>());
        let domain = Value::from_vec(vec![
            Value::from("|"),
            Value::from_vec(vec![Value::from("product_id"), Value::from("in"), ids_value(&template_product_ids)]),
            Value::from("&"),
            Value::from_vec(vec![Value::from("product_id"), Value::from("="), Value::Bool(false)]),
            Value::from_vec(vec![Value::from("product_tmpl_id"), Value::from("in"), ids_value(&template_ids)]),
        ]);
        let finished_product_boms = bom.search(&domain, 0, None, None).await?;
        // Python: `packagings |= finished_product_boms.uom_id`
        packagings = packagings.union_one(&finished_product_boms.recs("uom_id").await?)?;
    }
    Ok(packagings)
}

method! {
    /// `_get_available_packagings(self)` (product_label_layout.py:51).
    async fn _get_available_packagings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Records(available_packagings(recs).await?))
    }
}

method! {
    /// `_compute_available_packaging_ids(self)` (product_label_layout.py:84),
    /// `@api.depends('product_ids', 'product_tmpl_ids', 'product_uom_ids')`.
    async fn _compute_available_packaging_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            // Python: `wizard.available_packaging_ids = wizard._get_available_packagings()`
            let packagings = available_packagings(&wizard).await?;
            wizard.set("available_packaging_ids", rec_ids_value(&packagings)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_dimensions(self)` (product_label_layout.py:89),
    /// `@api.depends('print_format')`.
    async fn _compute_dimensions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let print_format = wizard.get("print_format").await?.to_string();
            // Python: `if 'x' in wizard.print_format:`
            if print_format.contains('x') {
                // Python: `columns, rows = wizard.print_format.split('x')`
                let mut parts = print_format.splitn(2, 'x');
                let columns = parts.next().unwrap_or("");
                let rows = parts.next().unwrap_or("");
                // Python: `wizard.columns = columns.isdigit() and int(columns) or 1`
                // — a parsed `0` is falsy, so `1`
                let columns: i64 = columns.parse().ok().filter(|count| *count != 0).unwrap_or(1);
                let rows: i64 = rows.parse().ok().filter(|count| *count != 0).unwrap_or(1);
                wizard.set("columns", Value::Int(columns)).await?;
                wizard.set("rows", Value::Int(rows)).await?;
            } else {
                // Python: `wizard.columns, wizard.rows = 1, 1`
                wizard.set("columns", v!(1)).await?;
                wizard.set("rows", v!(1)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_label_template_xml_id(self)` (product_label_layout.py:98).
    async fn _get_label_template_xml_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `label_size = self.zpl_template if self.print_format == 'zpl' else self.print_format`
        let print_format = recs.get("print_format").await?.to_string();
        let label_size = if print_format == "zpl" {
            recs.get("zpl_template").await?.to_string()
        } else {
            print_format
        };
        // Python: `return f'product.{self.barcode_format}_{label_size}_label'`
        let barcode_format = recs.get("barcode_format").await?.to_string();
        Ok(Ret::Value(Value::from(format!("product.{barcode_format}_{label_size}_label"))))
    }
}

method! {
    /// `_get_report_xml_id(self)` (product_label_layout.py:103).
    async fn _get_report_xml_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let print_format = recs.get("print_format").await?.to_string();
        // Python: `if self.print_format == 'zpl': ... 'dymo': ...`
        let xml_id = match print_format.as_str() {
            "zpl" => "product.report_product_template_label_zpl",
            "dymo" => "product.action_report_product_label_dymo",
            _ => "product.action_report_product_label_pdf",
        };
        Ok(Ret::Value(v!(xml_id)))
    }
}

method! {
    /// `_get_packaging_barcode(self, product, packaging)`
    /// (product_label_layout.py:111): the barcode of the product's packaging
    /// uom record for the given packaging.
    ///
    /// The `product` recordset crosses the dynamic call as the
    /// `{"model": ..., "ids": [...]}` object (a `product.product` or a
    /// `product.template`); the `packaging` as ids.
    async fn _get_packaging_barcode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product: Value = p.get("product", Value::Null)?;
        let packaging: Value = p.get("packaging", Value::Null)?;
        p.done()?;
        let product_recs = records_of_value(recs, &product, "product.product");
        let packaging_recs = recs.model("uom.uom").browse(ids_of_value(&packaging));
        // Python: `products = product if product.is_product_variant else product.product_variant_ids`
        let products = if product_recs.get("is_product_variant").await?.is_truthy() {
            product_recs.clone()
        } else {
            product_recs.recs("product_variant_ids").await?
        };
        // Python: `packaging_barcode = products.product_uom_ids.filtered(lambda product_uom:
        //          product_uom.uom_id == packaging)[:1].barcode`
        let packaging_uom = products
            .recs("product_uom_ids")
            .await?
            .filtered(|product_uom| {
                let packaging = packaging_recs.clone();
                Box::pin(async move { Ok(product_uom.recs("uom_id").await?.ids() == packaging.ids()) })
            })
            .await?
            .slice(0, Some(1));
        let barcode = packaging_uom.get("barcode").await?;
        // Python: `return packaging_barcode or ''`
        Ok(Ret::Value(if barcode.is_truthy() { barcode } else { v!("") }))
    }
}

/// The body of `_get_label_requests` (product_label_layout.py:116).
async fn label_requests(recs: &Records) -> OdooResult<Vec<LabelRequest>> {
    recs.ensure_one()?;
    // Python: `records = self.product_uom_ids or self.product_tmpl_ids or self.product_ids`
    let product_uoms = recs.recs("product_uom_ids").await?;
    let records = if !product_uoms.is_empty() {
        product_uoms.clone()
    } else {
        let templates = recs.recs("product_tmpl_ids").await?;
        if !templates.is_empty() {
            templates
        } else {
            recs.recs("product_ids").await?
        }
    };
    if records.is_empty() {
        // Python: `raise UserError(_("No product to print, if the product is
        //          archived please unarchive it before printing its label."))`
        return Err(OdooError::user(
            "No product to print, if the product is archived please unarchive it before \
             printing its label.",
        ));
    }
    // Python: `if self.product_uom_ids:` — whether the selection came from the
    // packaging uoms (the records are then `product.uom` entries)
    let from_packaging_uoms = !product_uoms.is_empty();
    let packaging = recs.recs("packaging_id").await?;

    let mut requests = Vec::with_capacity(records.len());
    for record in records.iter() {
        // Python: `product = record.product_id if self.product_uom_ids else record`
        let product = if from_packaging_uoms {
            record.recs("product_id").await?
        } else {
            record.clone()
        };
        // Python: `if self.product_uom_ids: barcode_value = record.barcode
        //          elif self.packaging_id: barcode_value = self._get_packaging_barcode(product, self.packaging_id)
        //          else: barcode_value = product.barcode or ''`
        let barcode_value = if from_packaging_uoms {
            record.get("barcode").await?
        } else if !packaging.is_empty() {
            ret_value(
                recs
                    .call(
                        "_get_packaging_barcode",
                        &[polymorphic_value(&product)?, rec_ids_value(&packaging)?],
                        &Object::new(),
                    )
                    .await?,
                "_get_packaging_barcode",
            )?
        } else {
            let barcode = product.get("barcode").await?;
            if barcode.is_truthy() { barcode } else { v!("") }
        };
        requests.push(LabelRequest {
            product,
            barcode_value,
            copies: recs.get("custom_quantity").await?.to_i64().unwrap_or(1),
            packaging: packaging.clone(),
        });
    }
    Ok(requests)
}

method! {
    /// `_get_label_requests(self)` (product_label_layout.py:116): one label
    /// request per selected record.
    ///
    /// The Python dicts hold recordsets; through the calling convention the
    /// method returns the requests as dicts whose `product` entry travels as
    /// the `{"model": ..., "ids": [...]}` object and whose `packaging` entry
    /// as ids (see the status file; the internal `_prepare_report_data` uses
    /// the `LabelRequest` structs).
    async fn _get_label_requests(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let requests = label_requests(recs).await?;
        let requests_value = requests
            .iter()
            .map(|request| {
                Ok(v!({
                    "product": polymorphic_value(&request.product)?,
                    "barcode_value": request.barcode_value.clone(),
                    "copies": v!(request.copies),
                    "packaging": rec_ids_value(&request.packaging)?,
                }))
            })
            .collect::<OdooResult<Vec<_>>>()?;
        Ok(Ret::Value(Value::from_vec(requests_value)))
    }
}

/// The body of `_prepare_label_values` (product_label_layout.py:143): the
/// values of one label, as rendered by the report templates.
async fn prepare_label_values(
    recs: &Records,
    product: &Records,
    barcode_value: &Value,
    copies: i64,
    packaging: &Records,
    secondary_text: &str,
) -> OdooResult<Object> {
    recs.ensure_one()?;
    // Python: `display_product = product.with_context(display_default_code=False)`
    let display_product = product.with_context(vals! {"display_default_code": false});
    // Python: `currency = (self.pricelist_id.currency_id or product.currency_id)
    //          if self.with_price else False`
    let with_price = recs.get("with_price").await?.is_truthy();
    let currency = if with_price {
        let pricelist_currency = recs.recs("pricelist_id").await?.recs("currency_id").await?;
        if !pricelist_currency.is_empty() {
            pricelist_currency
        } else {
            product.recs("currency_id").await?
        }
    } else {
        recs.model("res.currency").browse(())
    };

    // Python: `primary_value = ''` / `unit_price = None`
    let mut primary_value = v!("");
    let mut unit_price: Option<f64> = None;
    let mut base_unit_name = Value::Null;
    if with_price {
        // Python: `price = self.pricelist_id._get_product_price(product, 1,
        //          currency=currency, uom=packaging)`
        let pricelist = recs.recs("pricelist_id").await?;
        let price = ret_value(
            pricelist
                .call(
                    "_get_product_price",
                    &[rec_ids_value(product)?, v!(1)],
                    &vals! {"currency": rec_ids_value(&currency)?, "uom": rec_ids_value(packaging)?},
                )
                .await?,
            "product.pricelist._get_product_price",
        )?;
        let price = price.to_f64().unwrap_or(0.0);
        // Python: `primary_value = currency.format(price)`
        primary_value = ret_value(
            currency.call("format", &[Value::from(price)], &Object::new()).await?,
            "res.currency.format",
        )?;
        // Python: `if self.env['res.groups']._is_feature_enabled('product.group_show_uom_price')
        //          and product.base_unit_count and product.base_unit_name:`
        let feature_enabled = ret_bool(
            recs.model("res.groups")
                .call("_is_feature_enabled", &[v!("product.group_show_uom_price")], &Object::new())
                .await?,
            "res.groups._is_feature_enabled",
        )?;
        let base_unit_count = product.get("base_unit_count").await?;
        base_unit_name = product.get("base_unit_name").await?;
        if feature_enabled && base_unit_count.is_truthy() && base_unit_name.is_truthy() {
            // Python: `unit_price = product._get_base_unit_price(price)`
            let unit_price_value = ret_value(
                product
                    .call("_get_base_unit_price", &[Value::from(price)], &Object::new())
                    .await?,
                "product._get_base_unit_price",
            )?;
            unit_price = unit_price_value.to_f64();
        }
    }

    let mut values = Object::new();
    // Python: `'barcode_type': 'datamatrix' if self.barcode_format == 'qr' else 'barcode'`
    let barcode_format = recs.get("barcode_format").await?.to_string();
    values.insert(
        "barcode_type".to_string(),
        if barcode_format == "qr" { v!("datamatrix") } else { v!("barcode") },
    );
    // Python: `'barcode_value': barcode_value or ''` / `'barcode_text': barcode_value or ''`
    let barcode = if barcode_value.is_truthy() { barcode_value.clone() } else { v!("") };
    values.insert("barcode_value".to_string(), barcode.clone());
    values.insert("barcode_text".to_string(), barcode);
    values.insert("copies".to_string(), Value::Int(copies));
    // Python: `'extra_content': str(self.extra_html or '')`
    let extra_html = recs.get("extra_html").await?;
    values.insert(
        "extra_content".to_string(),
        if extra_html.is_truthy() { extra_html.to_string().into() } else { v!("") },
    );
    // Python: `'name': display_product.display_name if product.is_product_variant else product.name`
    let is_variant = product.get("is_product_variant").await?.is_truthy();
    let name = if is_variant {
        display_product.get("display_name").await?
    } else {
        product.get("name").await?
    };
    values.insert("name".to_string(), name);
    values.insert("primary_value".to_string(), primary_value);
    // Python: `'reference': product.default_code or ''`
    let default_code = product.get("default_code").await?;
    values.insert(
        "reference".to_string(),
        if default_code.is_truthy() { default_code } else { v!("") },
    );
    // Python: `'secondary_text': packaging.display_name if packaging else secondary_text`
    let secondary = if !packaging.is_empty() {
        packaging.get("display_name").await?
    } else {
        Value::from(secondary_text)
    };
    values.insert("secondary_text".to_string(), secondary);
    // Python: `'secondary_value': currency.format(unit_price) if unit_price is not None else ''`
    match unit_price {
        Some(unit_price) => {
            values.insert(
                "secondary_value".to_string(),
                ret_value(
                    currency.call("format", &[Value::from(unit_price)], &Object::new()).await?,
                    "res.currency.format",
                )?,
            );
            // Python: `'secondary_value_suffix': f'/{product.base_unit_name}'`
            values.insert(
                "secondary_value_suffix".to_string(),
                Value::from(format!("/{}", base_unit_name.to_string())),
            );
        }
        None => {
            values.insert("secondary_value".to_string(), v!(""));
            values.insert("secondary_value_suffix".to_string(), v!(""));
        }
    }
    Ok(values)
}

method! {
    /// `_prepare_label_values(self, product, barcode_value, copies, packaging,
    /// secondary_text='')` (product_label_layout.py:143).
    ///
    /// The `product` recordset parameter travels as the
    /// `{"model": ..., "ids": [...]}` object and `packaging` as ids; the
    /// method returns the label values dict.
    async fn _prepare_label_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product: Value = p.get("product", Value::Null)?;
        let barcode_value: Value = p.get("barcode_value", Value::Null)?;
        let copies: i64 = p.get("copies", 1)?;
        let packaging: Value = p.get("packaging", Value::Null)?;
        let secondary_text: String = p.get("secondary_text", String::new())?;
        p.done()?;
        let product_recs = records_of_value(recs, &product, "product.product");
        let packaging_recs = recs.model("uom.uom").browse(ids_of_value(&packaging));
        let values =
            prepare_label_values(recs, &product_recs, &barcode_value, copies, &packaging_recs, &secondary_text)
                .await?;
        Ok(Ret::Value(Value::Object(values)))
    }
}

/// The body of `_prepare_report_data` (product_label_layout.py:170): the
/// report xml id and the report data (the labels, the label template and the
/// layout).
async fn prepare_report_data(recs: &Records) -> OdooResult<(String, Value)> {
    // Python: `if self.custom_quantity <= 0: raise UserError(_('You need to set a positive quantity.'))`
    let custom_quantity = recs.get("custom_quantity").await?.to_i64().unwrap_or(1);
    if custom_quantity <= 0 {
        return Err(OdooError::user("You need to set a positive quantity."));
    }
    // Python: `xml_id = self._get_report_xml_id()`
    let xml_id = ret_value(
        recs.call("_get_report_xml_id", &[], &Object::new()).await?,
        "_get_report_xml_id",
    )?
    .to_string();
    let mut labels = Vec::new();
    for request in label_requests(recs).await? {
        // Python: `self._prepare_label_values(**label_request)`
        let values =
            prepare_label_values(recs, &request.product, &request.barcode_value, request.copies, &request.packaging, "")
                .await?;
        labels.push(Value::Object(values));
    }
    let label_template = ret_value(
        recs.call("_get_label_template_xml_id", &[], &Object::new()).await?,
        "_get_label_template_xml_id",
    )?;
    let rows = recs.get("rows").await?;
    let columns = recs.get("columns").await?;
    let data = v!({
        "labels": labels,
        "label_template": label_template,
        "layout": v!({"rows": rows, "columns": columns}),
    });
    Ok((xml_id, data))
}

method! {
    /// `_prepare_report_data(self)` (product_label_layout.py:170): the report
    /// xml id and the report data, as the array `[xml_id, data]` (the Python
    /// tuple).
    async fn _prepare_report_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let (xml_id, data) = prepare_report_data(recs).await?;
        Ok(Ret::Value(Value::from_vec(vec![Value::from(xml_id), data])))
    }
}

method! {
    /// `_save_user_defaults(self)` (product_label_layout.py:186): remember the
    /// chosen formats as the user's ir.default of the wizard.
    async fn _save_user_defaults(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `IrDefault = self.env['ir.default'].sudo()`
        let ir_default = recs.model("ir.default").sudo(true);
        let user_id = recs.env().uid();
        for field in ["barcode_format", "print_format"] {
            // Python: `IrDefault.set(self._name, 'barcode_format', self.barcode_format,
            //          user_id=self.env.uid)`
            let value = recs.get(field).await?;
            ir_default
                .call(
                    "set",
                    &[v!("product.label.layout"), Value::from(field), value],
                    &vals! {"user_id": user_id},
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `process(self)` (product_label_layout.py:192): build the report action
    /// of the chosen label report and remember the user defaults.
    async fn process(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `xml_id, data = self._prepare_report_data()`
        let (xml_id, data) = prepare_report_data(recs).await?;
        // Python: `report_action = self.env.ref(xml_id).report_action(None, data=data, config=False)`
        let report = recs
            .env()
            .ref_(&xml_id, true)
            .await?
            .ok_or_else(|| OdooError::internal(format!("No record found for unique ID {xml_id}")))?;
        let action = ret_value(
            report
                .call("report_action", &[null], &vals! {"data": data, "config": false})
                .await?,
            "ir.actions.report.report_action",
        )?;
        // Python: `self._save_user_defaults()`
        recs.call("_save_user_defaults", &[], &Object::new()).await?;
        // Python: `report_action.update({'close_on_report_download': True})`
        let mut action = action
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("report_action did not return a dict"))?;
        action.insert("close_on_report_download".to_string(), v!(true));
        Ok(Ret::Value(Value::Object(action)))
    }
}
