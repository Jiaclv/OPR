//! Port of `odoo/addons/product/models/product_product.py` (unit
//! product-mdl-product_product): `ProductProduct` (`product.product`).
//!
//! The class body (meta, fields, method registry) is this entry file; the
//! bodies of the ~90 methods live in the submodules next to it, cut along
//! the sections of the Python file: `compute` (the computed/inverse fields,
//! product_product.py:29-385 plus the quantity/tag/base-unit computes),
//! `barcode` (the barcode uniqueness machinery, :334-451), `search` (the
//! search handlers, name_search and the default_get/view helpers,
//! :29-37, :550-611, :1029-1222, :1387-1392, :1467-1472), `crud` (create /
//! write / archive / unlink / copy / onchanges, :592-628, :895-1027,
//! :1224-1267), `import_export` (the import_attribute_values machinery,
//! :630-708, :887-893) and `business` (the sellers / price / uom tools,
//! :1271-1472).
//!
//! `_inherits = {'product.template': 'product_tmpl_id'}` — the delegated
//! fields of the template (`list_price`, `uom_id`, `type`, ...) read and
//! write through the delegation machinery, exactly like Python. Every
//! `product.template` / `product.supplierinfo` / `uom.uom` /
//! `res.currency` method goes through the method chain (`recs.call`), like
//! the Python dispatch; recordsets travel the dynamic calls as ids
//! (contract §13), and the one polymorphic recordset parameter
//! (`duplicate_products` of `_build_duplicate_barcode_error_string`,
//! either product.product or product.template) crosses as the object
//! `{"model": <name>, "ids": [...]}`.

#[path = "product_product/compute.rs"]
pub mod compute;
#[path = "product_product/barcode.rs"]
pub mod barcode;
#[path = "product_product/search.rs"]
pub mod search;
#[path = "product_product/crud.rs"]
pub mod crud;
#[path = "product_product/import_export.rs"]
pub mod import_export;
#[path = "product_product/actions.rs"]
pub mod actions;
#[path = "product_product/business.rs"]
pub mod business;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef, IndexSpec};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, MethodCtx, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;
use odoo_orm::table_objects::TableObject;

/// `class ProductProduct(models.Model)` (product_product.py:15).
pub struct ProductProduct;

impl ModelDef for ProductProduct {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        let mut meta = ModelMeta::new("product.product") // _name
            .description("Product Variant") // _description
            .explanation(
                "A specific variant of a product.template (e.g., T-Shirt in size Large and color Red). \
                 This is the actual item that is bought, sold, and tracked in inventory.",
            ) // _explanation
            .inherits(&[("product.template", "product_tmpl_id")]) // _inherits
            .order("default_code, name, id") // _order
            .clear_cache_name("default") // _clear_cache_name
            // _clear_cache_on_fields = {'active', 'product_template_attribute_value_ids'}
            .clear_cache_on_fields(&["active", "product_template_attribute_value_ids"])
            // `_combination_unique = models.UniqueIndex(...)`: ensure there is at
            // most one active variant for each combination. There could be no
            // variant for a combination if using dynamic attributes.
            .index(TableObject::unique_index(
                "combination_unique",
                "(product_tmpl_id, combination_indices) WHERE active IS TRUE",
                "",
            ))
            // `_is_favorite_index = models.Index(...)`
            .index(TableObject::index("is_favorite_index", "(is_favorite) WHERE is_favorite IS TRUE"));
        // `_inherit = ['mail.thread', 'mail.activity.mixin']` — the mixins the
        // class inherits alongside its own definition
        meta.inherit = vec!["mail.thread".to_string(), "mail.activity.mixin".to_string()];
        meta
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // price_extra: catalog extra value only, sum of variant extra attributes
            FieldDef::float("price_extra")
                .string("Variant Price Extra")
                .compute("_compute_product_price_extra")
                .min_display_digits("Product Price")
                .help("This is the sum of the extra price of all attributes"),
            // lst_price: catalog value + extra, or custom value
            FieldDef::float("lst_price")
                .string("Sales Price")
                .compute("_compute_product_lst_price")
                .inverse("_inverse_product_lst_price")
                .min_display_digits("Product Price")
                .readonly(false)
                .store(true)
                .help(
                    "The sale price can be set manually or computed from the product template. \
                     Click on the 'Configure Variants' button to set the extra attribute prices.",
                ),
            FieldDef::char("default_code").string("Internal Reference").index(true),
            FieldDef::char("code").string("Reference").compute("_compute_product_code"),
            FieldDef::char("partner_ref").string("Customer Ref").compute("_compute_partner_ref"),
            FieldDef::boolean("active")
                .string("Active")
                .default(v!(true))
                .help("If unchecked, it will allow you to hide the product without removing it."),
            FieldDef::many2one("product_tmpl_id", "product.template")
                .string("Product Template")
                .bypass_search_access(true)
                .index(true)
                .ondelete("cascade")
                .required(true),
            FieldDef::char("barcode")
                .string("Barcode")
                .copy(false)
                .index(IndexSpec::BTreeNotNull)
                .help("International Article Number used for product identification."),
            FieldDef::one2many("product_uom_ids", "product.uom", "product_id")
                .string("Unit Barcode")
                .store(true),
            FieldDef::many2many(
                "product_template_attribute_value_ids",
                "product.template.attribute.value",
                "product_variant_combination",
                "product_product_id",
                "product_template_attribute_value_id",
            )
            .string("Attribute Values")
            .ondelete("restrict")
            .context(vals! {"display_attribute_name": false}),
            FieldDef::many2many(
                "product_template_variant_value_ids",
                "product.template.attribute.value",
                "product_variant_combination",
                "product_product_id",
                "product_template_attribute_value_id",
            )
            .string("Attributes")
            .domain(v!([v!(["attribute_line_id.value_count", ">", 1])]))
            .ondelete("restrict"),
            FieldDef::char("import_attribute_values")
                .string("Product Values")
                .compute("_compute_import_attribute_values")
                .inverse("_inverse_import_attribute_values")
                .store(false)
                .copy(false),
            FieldDef::char("combination_indices")
                .compute("_compute_combination_indices")
                .store(true)
                .index(true),
            FieldDef::boolean("is_product_variant").compute("_compute_is_product_variant"),
            FieldDef::many2many("extra_uom_ids", "uom.uom", "product_product_uom_rel", "product_product_id", "uom_uom_id")
                .string("Extra Packagings")
                .domain("[('id', '!=', uom_id)]")
                .help("Variant-specific additional packagings for this product which can be used for sales"),
            FieldDef::float("standard_price")
                .string("Cost")
                .company_dependent()
                .min_display_digits("Product Price")
                .groups("base.group_user")
                .tracking(true)
                .help(
                    "Value of the product (automatically computed in AVCO).\n\
                     Used to value the product when the purchase cost is not known (e.g. inventory adjustment).\n\
                     Used to compute margins on sale orders.",
                ),
            FieldDef::float("volume").string("Volume").digits("Volume"),
            FieldDef::float("weight").string("Weight").digits("Stock Weight"),
            FieldDef::float("qty_available")
                .string("Quantity On Hand")
                .company_dependent()
                .digits("Product Unit"),
            FieldDef::float("virtual_available")
                .string("Forecasted Quantity")
                .compute("_compute_quantities")
                .compute_sudo(false)
                .search("_search_virtual_available")
                .digits("Product Unit")
                .help("Forecasted quantity if all confirmed sales and purchase orders were delivered."),
            FieldDef::float("incoming_qty")
                .string("Incoming")
                .compute("_compute_quantities")
                .compute_sudo(false)
                .search("_search_incoming_qty")
                .digits("Product Unit")
                .help("Quantity of planned incoming quantities from all confirmed purchase orders not received."),
            FieldDef::float("outgoing_qty")
                .string("Outgoing")
                .compute("_compute_quantities")
                .compute_sudo(false)
                .search("_search_outgoing_qty")
                .digits("Product Unit")
                .help("Quantity of planned outgoing quantities from all confirmed sale orders not delivered."),
            FieldDef::float("free_qty")
                .string("Free To Use")
                .compute("_compute_quantities")
                .compute_sudo(false)
                .digits("Product Unit")
                .help("Quantity on hand minus outgoing quantity."),
            FieldDef::one2many("pricelist_rule_ids", "product.pricelist.item", "product_id")
                .string("Pricelist Rules")
                .compute("_compute_pricelist_rule_ids")
                .inverse("_inverse_pricelist_rule_ids")
                .readonly(false),
            // Python computes the domain from `self._name`; the port wraps it in
            // the equivalent closure
            FieldDef::one2many("product_document_ids", "product.document", "res_id")
                .string("Documents")
                .domain(DomainSpec::Callable(Arc::new(product_document_ids_domain))),
            FieldDef::integer("product_document_count")
                .string("Documents Count")
                .compute("_compute_product_document_count"),
            FieldDef::many2many(
                "additional_product_tag_ids",
                "product.tag",
                "product_tag_product_product_rel",
                "product_product_id",
                "product_tag_id",
            )
            .string("Variant Tags")
            .domain("[('id', 'not in', product_tag_ids)]"),
            // Python leaves relation/columns implicit; the setup computes them
            FieldDef::many2many("all_product_tag_ids", "product.tag", "", "", "")
                .compute("_compute_all_product_tag_ids")
                .search("_search_all_product_tag_ids"),
            // all image_variant fields are technical and should not be displayed to the user
            FieldDef::image("image_variant_1920")
                .string("Variant Image")
                .image_option("max_width", 1920)
                .image_option("max_height", 1920),
            // resized fields stored (as attachment) for performance
            FieldDef::image("image_variant_1024")
                .string("Variant Image 1024")
                .related("image_variant_1920")
                .image_option("max_width", 1024)
                .image_option("max_height", 1024)
                .store(true),
            FieldDef::image("image_variant_512")
                .string("Variant Image 512")
                .related("image_variant_1920")
                .image_option("max_width", 512)
                .image_option("max_height", 512)
                .store(true),
            FieldDef::image("image_variant_256")
                .string("Variant Image 256")
                .related("image_variant_1920")
                .image_option("max_width", 256)
                .image_option("max_height", 256)
                .store(true),
            FieldDef::image("image_variant_128")
                .string("Variant Image 128")
                .related("image_variant_1920")
                .image_option("max_width", 128)
                .image_option("max_height", 128)
                .store(true),
            FieldDef::boolean("can_image_variant_1024_be_zoomed")
                .string("Can Variant Image 1024 be zoomed")
                .compute("_compute_can_image_variant_1024_be_zoomed")
                .store(true),
            // Computed fields that are used to create a fallback to the template if
            // necessary, it's recommended to display those fields to the user.
            FieldDef::image("image_1920")
                .string("Image")
                .compute("_compute_image_1920")
                .inverse("_set_image_1920"),
            FieldDef::image("image_1024").string("Image 1024").compute("_compute_image_1024"),
            FieldDef::image("image_512").string("Image 512").compute("_compute_image_512"),
            FieldDef::image("image_256").string("Image 256").compute("_compute_image_256"),
            FieldDef::image("image_128").string("Image 128").compute("_compute_image_128"),
            FieldDef::boolean("can_image_1024_be_zoomed")
                .string("Can Image 1024 be zoomed")
                .compute("_compute_can_image_1024_be_zoomed"),
            FieldDef::datetime("write_date").compute("_compute_write_date").store(true),
            FieldDef::boolean("is_favorite")
                .related("product_tmpl_id.is_favorite")
                .readonly(false)
                .store(true),
            FieldDef::float("base_unit_count")
                .string("Reference Unit")
                .help("Display base unit price. Set to 0 to hide it for this product.")
                .required(true)
                .default(v!(1))
                // Force NUMERIC with unlimited precision, as for `uom.uom.relative_factor`,
                // to support very small ratios, e.g. one unit in a box of 10000.
                .digits(false),
            FieldDef::many2one("base_unit_id", "product.base.unit")
                .string("Custom Unit of Measure")
                .help("Define a custom unit to display in the price per unit of measure field."),
            FieldDef::monetary("base_unit_price", "currency_id")
                .string("Price Per Unit")
                .compute("_compute_base_unit_price"),
            FieldDef::char("base_unit_name")
                .help(
                    "Displays the custom unit for the products if defined or the selected unit of measure \
                     otherwise.",
                )
                .compute("_compute_base_unit_name"),
            FieldDef::boolean("catalog_is_in_order")
                .search("_search_is_in_catalog_order")
                .store(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("default_get", search::default_get).model(),
            Method::new("_search_is_in_catalog_order", search::_search_is_in_catalog_order),
            // @api.depends('image_variant_1920', 'image_variant_1024')
            Method::new("_compute_can_image_variant_1024_be_zoomed", compute::_compute_can_image_variant_1024_be_zoomed)
                .depends(&["image_variant_1920", "image_variant_1024"]),
            Method::new("_set_template_field", compute::_set_template_field),
            // @api.depends('product_tmpl_id.pricelist_rule_ids')
            Method::new("_compute_pricelist_rule_ids", compute::_compute_pricelist_rule_ids)
                .depends(&["product_tmpl_id.pricelist_rule_ids"]),
            Method::new("_inverse_pricelist_rule_ids", compute::_inverse_pricelist_rule_ids),
            // @api.depends("product_tmpl_id.write_date")
            Method::new("_compute_write_date", compute::_compute_write_date).depends(&["product_tmpl_id.write_date"]),
            Method::new("_compute_image_1920", compute::_compute_image_1920),
            Method::new("_set_image_1920", compute::_set_image_1920),
            Method::new("_compute_image_1024", compute::_compute_image_1024),
            Method::new("_compute_image_512", compute::_compute_image_512),
            Method::new("_compute_image_256", compute::_compute_image_256),
            Method::new("_compute_image_128", compute::_compute_image_128),
            Method::new("_compute_can_image_1024_be_zoomed", compute::_compute_can_image_1024_be_zoomed),
            Method::new("_get_placeholder_filename", business::_get_placeholder_filename),
            Method::new("_get_product_placeholder_filename", business::_get_product_placeholder_filename),
            Method::new("_get_barcodes_by_company", barcode::_get_barcodes_by_company),
            Method::new("_get_barcode_search_domain", barcode::_get_barcode_search_domain),
            Method::new("_build_duplicate_barcode_error_string", barcode::_build_duplicate_barcode_error_string),
            Method::new("_build_duplicate_barcode_error_note", barcode::_build_duplicate_barcode_error_note),
            Method::new("_check_duplicated_product_barcodes", barcode::_check_duplicated_product_barcodes),
            Method::new("_check_duplicated_template_barcodes", barcode::_check_duplicated_template_barcodes),
            Method::new("_check_duplicated_packaging_barcodes", barcode::_check_duplicated_packaging_barcodes),
            Method::new("_check_barcode_uniqueness", barcode::_check_barcode_uniqueness),
            // @api.constrains('company_id')
            Method::new("_check_company_id", barcode::_check_company_id).constrains(&["company_id"]),
            Method::new("_get_invoice_policy", crud::_get_invoice_policy),
            // @api.depends('product_template_attribute_value_ids')
            Method::new("_compute_combination_indices", compute::_compute_combination_indices)
                .depends(&["product_template_attribute_value_ids"]),
            Method::new("_compute_is_product_variant", compute::_compute_is_product_variant),
            // @api.depends("product_template_attribute_value_ids.price_extra")
            Method::new("_compute_product_price_extra", compute::_compute_product_price_extra)
                .depends(&["product_template_attribute_value_ids.price_extra"]),
            // @api.depends('list_price', 'price_extra')
            Method::new("_compute_product_lst_price", compute::_compute_product_lst_price)
                .depends(&["list_price", "price_extra"]),
            Method::new("_inverse_product_lst_price", compute::_inverse_product_lst_price),
            // @api.depends_context('partner_id')
            Method::new("_compute_product_code", compute::_compute_product_code).depends_context(&["partner_id"]),
            // @api.depends_context('partner_id')
            Method::new("_compute_partner_ref", compute::_compute_partner_ref).depends_context(&["partner_id"]),
            // @api.depends_context('to_date')
            Method::new("_compute_quantities", compute::_compute_quantities).depends_context(&["to_date"]),
            Method::new("_compute_forecasted_without_stock", compute::_compute_forecasted_without_stock),
            Method::new("_update_standard_price", compute::_update_standard_price),
            Method::new("_search_virtual_available", search::_search_virtual_available),
            Method::new("_search_incoming_qty", search::_search_incoming_qty),
            Method::new("_search_outgoing_qty", search::_search_outgoing_qty),
            Method::new("_search_product_quantity", search::_search_product_quantity),
            Method::new("_compute_product_document_count", compute::_compute_product_document_count),
            // @api.depends('product_tag_ids', 'additional_product_tag_ids')
            Method::new("_compute_all_product_tag_ids", compute::_compute_all_product_tag_ids)
                .depends(&["product_tag_ids", "additional_product_tag_ids"]),
            Method::new("_search_all_product_tag_ids", search::_search_all_product_tag_ids),
            // @api.onchange('standard_price')
            Method::new("_onchange_standard_price", crud::_onchange_standard_price).onchange(&["standard_price"]),
            // @api.onchange('default_code')
            Method::new("_onchange_default_code", crud::_onchange_default_code).onchange(&["default_code"]),
            Method::new("_trigger_uom_warning", crud::_trigger_uom_warning),
            // @api.onchange('uom_id')
            Method::new("_onchange_uom_id", crud::_onchange_uom_id).onchange(&["uom_id"]),
            Method::new("_inverse_import_attribute_values", import_export::_inverse_import_attribute_values),
            // @api.depends('product_template_attribute_value_ids')
            Method::new("_compute_import_attribute_values", import_export::_compute_import_attribute_values)
                .depends(&["product_template_attribute_value_ids"]),
            Method::new("_get_base_unit_price", compute::_get_base_unit_price),
            // @api.depends('lst_price', 'base_unit_count')
            Method::new("_compute_base_unit_price", compute::_compute_base_unit_price)
                .depends(&["lst_price", "base_unit_count"]),
            // @api.depends('uom_name', 'base_unit_id')
            Method::new("_compute_base_unit_name", compute::_compute_base_unit_name)
                .depends(&["uom_name", "base_unit_id"]),
            // @api.constrains('base_unit_count')
            Method::new("_check_base_unit_count", barcode::_check_base_unit_count)
                .constrains(&["base_unit_count"]),
            Method::new("_load_records_write", import_export::_load_records_write).private(),
            Method::new("_load_records_create", import_export::_load_records_create).private(),
            // @api.model
            Method::new("load", import_export::load).model(),
            // @api.model_create_multi
            Method::new("create", crud::create).model().create_multi(),
            Method::new("write", crud::write),
            Method::new("action_archive", crud::action_archive),
            Method::new("action_unarchive", crud::action_unarchive),
            Method::new("unlink", crud::unlink),
            Method::new("_filter_to_unlink", crud::_filter_to_unlink),
            Method::new("_unlink_or_archive", crud::_unlink_or_archive),
            Method::new("copy", crud::copy),
            // @api.model
            Method::new("_search", search::_search).model(),
            // @api.depends('name', 'default_code', 'product_tmpl_id', 'purchase_ok')
            // @api.depends_context('display_default_code', 'seller_id', 'company_id', 'partner_id',
            //     'formatted_display_name', 'lang')
            Method::new("_compute_display_name", search::_compute_display_name)
                .depends(&["name", "default_code", "product_tmpl_id", "purchase_ok"])
                .depends_context(&[
                    "display_default_code",
                    "seller_id",
                    "company_id",
                    "partner_id",
                    "formatted_display_name",
                    "lang",
                ]),
            // @api.model
            Method::new("_search_display_name", search::_search_display_name).model(),
            // @api.model
            Method::new("name_search", search::name_search).model().readonly(),
            // @api.model
            Method::new("view_header_get", search::view_header_get).model(),
            // @api.readonly
            Method::new("action_open_label_layout", actions::action_open_label_layout).readonly(),
            Method::new("open_product_template", actions::open_product_template),
            // @api.readonly
            Method::new("action_open_documents", actions::action_open_documents).readonly(),
            Method::new("action_open_packaging_barcodes", actions::action_open_packaging_barcodes),
            Method::new("_prepare_sellers", business::_prepare_sellers),
            Method::new("_get_filtered_sellers", business::_get_filtered_sellers),
            Method::new("_select_seller", business::_select_seller),
            Method::new("_get_product_price_context", business::_get_product_price_context),
            Method::new("_get_no_variant_attributes_price_extra", business::_get_no_variant_attributes_price_extra),
            Method::new("_get_attributes_extra_price", business::_get_attributes_extra_price),
            Method::new("_price_compute", business::_price_compute),
            // @api.model
            Method::new("get_empty_list_help", search::get_empty_list_help).model(),
            Method::new("get_product_multiline_description_sale", business::get_product_multiline_description_sale),
            Method::new("_is_variant_possible", business::_is_variant_possible),
            Method::new("get_contextual_price", business::get_contextual_price),
            Method::new("_get_contextual_price", business::_get_contextual_price),
            Method::new("_get_contextual_discount", business::_get_contextual_discount),
            Method::new("_update_uom", business::_update_uom),
            Method::new("_has_multiple_uoms", business::_has_multiple_uoms),
            Method::new("_get_available_uoms", business::_get_available_uoms),
            Method::new("_get_main_uom", business::_get_main_uom),
            // @api.model
            Method::new("search_panel_select_range", search::search_panel_select_range).model(),
        ]
    }
}

/// The `domain=lambda self: [('res_model', '=', self._name)]` of
/// `product_document_ids`.
pub(crate) fn product_document_ids_domain<'a>(
    recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        Ok(Ret::Value(v!([v!(["res_model", "=", recs.model_name()])])))
    })
}

// ---------------------------------------------------------------------------
// Shared helpers: the dynamic-call plumbing (a recordset travels through a
// dynamic call as its ids, contract §13; the receiver browses them back on
// the model it knows).
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value), as database ids.
pub(crate) fn db_ids_of_value(value: &Value) -> Vec<i64> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(*id),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(Value::as_i64));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The `Object` a dynamic call returned (Python: a dict result).
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret_value(ret, what)? {
        Value::Object(object) => Ok(object),
        value @ (Value::Bool(false) | Value::Null) => {
            let _ = value;
            Ok(Object::new())
        }
        value => Err(OdooError::internal(format!(
            "{what} did not return a dict, got {}",
            value.py_repr()
        ))),
    }
}

/// The recordset a dynamic call returned (Python: a recordset result).
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Err(OdooError::internal(format!("{what} did not return a recordset"))),
        Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The recordset a dynamic call returned, when the method may hand back the
/// ids of the recordset instead of a `Ret::Records` (contract §13 allows
/// both shapes across a dynamic call): the ids are browsed on the model of
/// the receiver (Python: a recordset result, `Ret::None` the empty one).
pub(crate) fn ret_records_or_ids(ret: Ret, recs: &Records, _what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        Ret::None => Ok(recs.browse(())),
        Ret::Value(value) => {
            let ids = db_ids_of_value(&value);
            Ok(recs.env().model(recs.model_name()).browse(ids.into_iter().map(Id::Db).collect::<Vec<_>>()))
        }
    }
}

/// The `{"model": <name>, "ids": [...]}` value a polymorphic recordset
/// parameter (`duplicate_products`, either `product.product` or
/// `product.template`) crosses a dynamic call with; an empty recordset gives
/// `False` (Python passes the recordset itself).
pub(crate) fn model_ids_value(recs: &Records) -> OdooResult<Value> {
    if recs.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(vals! {
        "model": recs.model_name(),
        "ids": rec_ids_value(recs)?,
    }
    .into())
}

/// The recordset a `model_ids_value` stands for, browsed on the model the
/// value names (`None`/`False` gives the empty recordset, like the falsy
/// Python recordset).
pub(crate) fn records_of_model_ids_value(recs: &Records, value: &Value) -> OdooResult<Records> {
    let Some(object) = value.as_object() else {
        return Ok(recs.browse(()));
    };
    let Some(model) = object.get("model").and_then(Value::as_str) else {
        return Ok(recs.browse(()));
    };
    let ids = db_ids_of_value(object.get("ids").unwrap_or(&Value::Null));
    Ok(recs.env().model(model).browse(ids.into_iter().map(Id::Db).collect::<Vec<_>>()))
}

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ProductProduct)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::NewId;
    use odoo_orm::method::{Method, MethodCtx, MethodFn, Params};
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    use super::*;

    /// The `MethodFn` of a registered method of the model.
    fn fn_of(name: &str) -> MethodFn {
        ProductProduct
            .methods()
            .into_iter()
            .find(|m| m.name == name)
            .unwrap_or_else(|| panic!("method {name} not registered"))
            .func
    }

    /// The test stand-in of `product.template.attribute.value._ids2str`
    /// (product_template_attribute_value.py:175), which this unit calls
    /// dynamically; the ported body lives in the
    /// `product-mdl-product_template_attribute_line` unit.
    fn fixture_ids2str<'a>(
        recs: &'a Records, args: &'a [Value], kwargs: &'a Object, _cx: &'a mut MethodCtx,
    ) -> odoo_orm::method::BoxedMethod<'a> {
        Params::new(args, kwargs).done().unwrap();
        Box::pin(async move {
            let mut ids = recs.int_ids()?;
            ids.sort_unstable();
            Ok(Ret::Value(Value::from(ids.into_iter().map(|i| i.to_string()).collect::<Vec<_>>().join(","))))
        })
    }

    /// A registry with a bare `product.product` class (the unit's fields, plus
    /// the template fields the `_inherits` delegation would carry over) and
    /// the comodels the tests navigate through, on the null cursor.
    fn test_env() -> Environment {
        let mut registry = Registry::init("pp_test", Vec::new());
        let mut class = ModelClass::new("product.product", ProductProduct.meta());
        let mut fields = vec![
            FieldDef::id(),
            FieldDef::char("display_name"),
            FieldDef::char("name"),
            FieldDef::many2one("create_uid", "res.users"),
            FieldDef::datetime("create_date"),
            FieldDef::many2one("write_uid", "res.users"),
            FieldDef::datetime("write_date"),
            // the delegated fields of `product.template` the fixture exercises
            // (the real registry copies them over as inherited fields)
            FieldDef::float("list_price"),
            FieldDef::char("type"),
            FieldDef::boolean("is_storable"),
            FieldDef::char("uom_name"),
            FieldDef::text("description_sale"),
            FieldDef::float("qty_available"),
        ];
        fields.extend(ProductProduct.fields());
        for field in fields {
            let fname = field.name.clone();
            let mut field = field;
            prepare_fixture_field(&mut field);
            field.setup_attrs("product.product", &fname);
            class.fields.insert(fname, field);
        }
        install_base_chains(&mut class, ProductProduct.methods());
        registry.set_model("product.product", Arc::new(class));
        // the comodels and navigation targets
        let comodels: Vec<(&str, Vec<FieldDef>)> = vec![
            ("product.template", vec![]),
            ("product.template.attribute.value", vec![FieldDef::integer("price_extra")]),
            ("res.company", vec![]),
            ("res.users", vec![]),
            // the navigation targets of the compute paths on records under
            // construction (the new-record reads browse the comodel even when
            // the value is falsy)
            ("product.base.unit", vec![]),
            ("ir.default", vec![]),
        ];
        // The bare `product.template.attribute.value` class needs the
        // `_ids2str` of the `product-mdl-product_template_attribute_line`
        // unit (this unit calls it dynamically); the fixture registers the
        // documented body (the sorted ids joined with ',') as a stand-in.
        for (name, extra_fields) in comodels {
            let mut class = ModelClass::new(name, ModelMeta::new(name));
            let mut fields = vec![
                FieldDef::id(),
                FieldDef::char("display_name"),
                FieldDef::char("name"),
                FieldDef::many2one("create_uid", "res.users"),
                FieldDef::datetime("create_date"),
                FieldDef::many2one("write_uid", "res.users"),
                FieldDef::datetime("write_date"),
            ];
            fields.extend(extra_fields);
            for field in fields {
                let fname = field.name.clone();
                let mut field = field;
                prepare_fixture_field(&mut field);
                field.setup_attrs(name, &fname);
                class.fields.insert(fname, field);
            }
            install_base_chains(&mut class, Vec::new());
            registry.set_model(name, Arc::new(class));
        }
        let mut ptav_class = (*registry.models.get("product.template.attribute.value").cloned().unwrap()).clone();
        let mut chains = ptav_class.methods.clone();
        chains.insert(
            "_ids2str".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_ids2str", fixture_ids2str)])),
        );
        ptav_class.methods = chains;
        registry.set_model("product.template.attribute.value", Arc::new(ptav_class));
        Environment::null_cursor(Arc::new(registry))
    }

    /// Prepare a field for the bare test registry: fill the relation table
    /// and columns of a m2m whose Python declaration leaves them implicit
    /// (the registry setup computes them at load time), and drop the
    /// `decimal.precision` name of a Float digits (the precision model is not
    /// in the bare registry).
    fn prepare_fixture_field(field: &mut FieldDef) {
        if let odoo_orm::fields::FieldArgs::Many2many { relation, column1, column2, .. } = &mut field.args {
            let is_empty = |value: &Option<String>| value.as_deref().map(str::is_empty).unwrap_or(true);
            if is_empty(relation) {
                *relation = Some("test_rel".to_string());
            }
            if is_empty(column1) {
                *column1 = Some("col1_id".to_string());
            }
            if is_empty(column2) {
                *column2 = Some("col2_id".to_string());
            }
        }
        if let odoo_orm::fields::FieldArgs::Float { digits, .. } = &mut field.args {
            *digits = None;
        }
    }

    /// Install the base methods on a bare test class, with ``own`` first in
    /// each chain (the registry composition order).
    fn install_base_chains(class: &mut ModelClass, own: Vec<Method>) {
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in own {
            chains.entry(method.name.to_string()).or_default().insert(0, method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
    }

    /// A fresh `MethodCtx` positioned on a single-method chain: enough for the
    /// method bodies that never call `super()`.
    fn no_ctx() -> MethodCtx {
        MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0)
    }

    #[test]
    fn test_defs_and_meta_match_the_python_definitions() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        assert!(defs.iter().all(|def| def.module() == "product"));
        let meta = ProductProduct.meta();
        assert_eq!(meta.name.as_deref(), Some("product.product"));
        assert_eq!(meta.description.as_deref(), Some("Product Variant"));
        assert_eq!(
            meta.explanation.as_deref(),
            Some(
                "A specific variant of a product.template (e.g., T-Shirt in size Large and color Red). \
                 This is the actual item that is bought, sold, and tracked in inventory."
            )
        );
        assert_eq!(meta.order.as_deref(), Some("default_code, name, id"));
        assert_eq!(
            meta.inherits,
            vec![("product.template".to_string(), "product_tmpl_id".to_string())]
        );
        assert_eq!(
            meta.inherit,
            vec!["mail.thread".to_string(), "mail.activity.mixin".to_string()]
        );
        assert_eq!(meta.clear_cache_name.as_deref(), Some("default"));
        assert_eq!(
            meta.clear_cache_on_fields.as_ref().and_then(|fields| fields.clone()),
            Some(vec![
                "active".to_string(),
                "product_template_attribute_value_ids".to_string()
            ])
        );
        // `_combination_unique` and `_is_favorite_index` — `get_definition`
        // carries the kind, like Python's `str(table_object)`
        assert_eq!(meta.indexes.len(), 2);
        assert_eq!(meta.indexes[0].name, "combination_unique");
        assert_eq!(
            meta.indexes[0].get_definition(),
            "UNIQUE INDEX (product_tmpl_id, combination_indices) WHERE active IS TRUE"
        );
        assert_eq!(meta.indexes[1].name, "is_favorite_index");
        assert_eq!(meta.indexes[1].get_definition(), "INDEX (is_favorite) WHERE is_favorite IS TRUE");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = ProductProduct.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "price_extra",
                "lst_price",
                "default_code",
                "code",
                "partner_ref",
                "active",
                "product_tmpl_id",
                "barcode",
                "product_uom_ids",
                "product_template_attribute_value_ids",
                "product_template_variant_value_ids",
                "import_attribute_values",
                "combination_indices",
                "is_product_variant",
                "extra_uom_ids",
                "standard_price",
                "volume",
                "weight",
                "qty_available",
                "virtual_available",
                "incoming_qty",
                "outgoing_qty",
                "free_qty",
                "pricelist_rule_ids",
                "product_document_ids",
                "product_document_count",
                "additional_product_tag_ids",
                "all_product_tag_ids",
                "image_variant_1920",
                "image_variant_1024",
                "image_variant_512",
                "image_variant_256",
                "image_variant_128",
                "can_image_variant_1024_be_zoomed",
                "image_1920",
                "image_1024",
                "image_512",
                "image_256",
                "image_128",
                "can_image_1024_be_zoomed",
                "write_date",
                "is_favorite",
                "base_unit_count",
                "base_unit_id",
                "base_unit_price",
                "base_unit_name",
                "catalog_is_in_order",
            ]
        );
        let barcode = fields.iter().find(|f| f.name == "barcode").unwrap();
        assert_eq!(barcode.index, Some(odoo_orm::fields::IndexSpec::BTreeNotNull));
        assert_eq!(barcode.copy, Some(false));
        let lst_price = fields.iter().find(|f| f.name == "lst_price").unwrap();
        assert_eq!(lst_price.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_product_lst_price"));
        assert_eq!(lst_price.inverse.as_ref().and_then(|c| c.as_name()), Some("_inverse_product_lst_price"));
        assert_eq!(lst_price.store, Some(true));
        let standard_price = fields.iter().find(|f| f.name == "standard_price").unwrap();
        assert!(standard_price.company_dependent);
        assert!(matches!(
            &standard_price.groups,
            Some(odoo_orm::fields::GroupsSpec::XmlIds(xmlids)) if xmlids == "base.group_user"
        ));
        let combination = fields.iter().find(|f| f.name == "product_template_attribute_value_ids").unwrap();
        assert_eq!(combination.args.comodel(), Some("product.template.attribute.value"));
        let base_unit_count = fields.iter().find(|f| f.name == "base_unit_count").unwrap();
        // Python: `digits=0` — the falsy NUMERIC form without fixed precision
        assert!(matches!(
            &base_unit_count.args,
            odoo_orm::fields::FieldArgs::Float { digits: Some(odoo_orm::fields::FloatDigits::NoPrecision), .. }
        ));
        let write_date = fields.iter().find(|f| f.name == "write_date").unwrap();
        assert_eq!(write_date.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_write_date"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = ProductProduct.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "default_get",
                "_search_is_in_catalog_order",
                "_compute_can_image_variant_1024_be_zoomed",
                "_set_template_field",
                "_compute_pricelist_rule_ids",
                "_inverse_pricelist_rule_ids",
                "_compute_write_date",
                "_compute_image_1920",
                "_set_image_1920",
                "_compute_image_1024",
                "_compute_image_512",
                "_compute_image_256",
                "_compute_image_128",
                "_compute_can_image_1024_be_zoomed",
                "_get_placeholder_filename",
                "_get_product_placeholder_filename",
                "_get_barcodes_by_company",
                "_get_barcode_search_domain",
                "_build_duplicate_barcode_error_string",
                "_build_duplicate_barcode_error_note",
                "_check_duplicated_product_barcodes",
                "_check_duplicated_template_barcodes",
                "_check_duplicated_packaging_barcodes",
                "_check_barcode_uniqueness",
                "_check_company_id",
                "_get_invoice_policy",
                "_compute_combination_indices",
                "_compute_is_product_variant",
                "_compute_product_price_extra",
                "_compute_product_lst_price",
                "_inverse_product_lst_price",
                "_compute_product_code",
                "_compute_partner_ref",
                "_compute_quantities",
                "_compute_forecasted_without_stock",
                "_update_standard_price",
                "_search_virtual_available",
                "_search_incoming_qty",
                "_search_outgoing_qty",
                "_search_product_quantity",
                "_compute_product_document_count",
                "_compute_all_product_tag_ids",
                "_search_all_product_tag_ids",
                "_onchange_standard_price",
                "_onchange_default_code",
                "_trigger_uom_warning",
                "_onchange_uom_id",
                "_inverse_import_attribute_values",
                "_compute_import_attribute_values",
                "_get_base_unit_price",
                "_compute_base_unit_price",
                "_compute_base_unit_name",
                "_check_base_unit_count",
                "_load_records_write",
                "_load_records_create",
                "load",
                "create",
                "write",
                "action_archive",
                "action_unarchive",
                "unlink",
                "_filter_to_unlink",
                "_unlink_or_archive",
                "copy",
                "_search",
                "_compute_display_name",
                "_search_display_name",
                "name_search",
                "view_header_get",
                "action_open_label_layout",
                "open_product_template",
                "action_open_documents",
                "action_open_packaging_barcodes",
                "_prepare_sellers",
                "_get_filtered_sellers",
                "_select_seller",
                "_get_product_price_context",
                "_get_no_variant_attributes_price_extra",
                "_get_attributes_extra_price",
                "_price_compute",
                "get_empty_list_help",
                "get_product_multiline_description_sale",
                "_is_variant_possible",
                "get_contextual_price",
                "_get_contextual_price",
                "_get_contextual_discount",
                "_update_uom",
                "_has_multiple_uoms",
                "_get_available_uoms",
                "_get_main_uom",
                "search_panel_select_range",
            ]
        );
        let create = methods.iter().find(|m| m.name == "create").unwrap();
        assert!(create.flags.model && create.flags.create_multi);
        let constrains = methods.iter().find(|m| m.name == "_check_company_id").unwrap();
        assert_eq!(constrains.flags.constrains, vec!["company_id"]);
        let readonly = methods.iter().find(|m| m.name == "action_open_label_layout").unwrap();
        assert!(readonly.flags.readonly);
        let depends = methods.iter().find(|m| m.name == "_compute_display_name").unwrap();
        assert_eq!(
            depends.flags.depends_context,
            vec!["display_default_code", "seller_id", "company_id", "partner_id", "formatted_display_name", "lang"]
        );
        let search_field = methods.iter().find(|m| m.name == "virtual_available")
            .is_none();
        assert!(search_field, "the search handlers are methods, not field names");
    }

    #[tokio::test]
    async fn test_compute_is_product_variant_and_combination_indices() {
        let env = test_env();
        // a record under construction: the compute-path `set` writes the cache
        // without the business-logic write (like the protected compute path)
        let recs = env.model("product.product").browse(vec![Id::New(NewId::new())]);
        recs
            .update_cache(
                vals! {"combination_indices": "x", "is_product_variant": false, "product_template_attribute_value_ids": false},
                false,
            )
            .await
            .unwrap();
        fn_of("_compute_is_product_variant")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(recs.get("is_product_variant").await.unwrap(), v!(true));
        // the m2m reads empty and `_ids2str` gives the empty string
        fn_of("_compute_combination_indices")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(recs.get("combination_indices").await.unwrap(), v!(""));
    }

    #[tokio::test]
    async fn test_compute_product_price_extra_and_lst_price() {
        let env = test_env();
        let recs = env.model("product.product").browse(vec![Id::New(NewId::new())]);
        recs
            .update_cache(
                vals! {"list_price": 100.0, "price_extra": 2.5, "product_template_attribute_value_ids": false},
                false,
            )
            .await
            .unwrap();
        // the ptavs m2m reads empty: the sum of the extra prices is 0.0
        fn_of("_compute_product_price_extra")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(recs.get("price_extra").await.unwrap(), v!(0.0));
        // with extra prices on the values (re-cached: Python would recompute
        // through the trigger tree), lst_price is the template price plus the
        // sum of the extras
        recs.update_cache(vals! {"price_extra": 2.5}, false).await.unwrap();
        fn_of("_compute_product_lst_price")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(recs.get("lst_price").await.unwrap(), v!(102.5));
    }

    #[tokio::test]
    async fn test_get_base_unit_price_and_base_unit_name() {
        let env = test_env();
        let recs = env.model("product.product").browse(vec![Id::New(NewId::new())]);
        // Python: `return self.base_unit_count and price / self.base_unit_count`
        recs.update_cache(vals! {"base_unit_count": 0.0}, false).await.unwrap();
        let ret = fn_of("_get_base_unit_price")(&recs, &[v!(10.0)], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(super::ret_value(ret, "_get_base_unit_price").unwrap(), v!(0.0));
        recs.update_cache(vals! {"base_unit_count": 4.0, "uom_name": "Units", "base_unit_id": false}, false)
            .await
            .unwrap();
        let ret = fn_of("_get_base_unit_price")(&recs, &[v!(10.0)], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(super::ret_value(ret, "_get_base_unit_price").unwrap(), v!(2.5));
        // Python: `product.base_unit_name = product.base_unit_id.name or product.uom_name`
        fn_of("_compute_base_unit_name")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(recs.get("base_unit_name").await.unwrap(), v!("Units"));
    }

    #[tokio::test]
    async fn test_check_base_unit_count_rejects_negative() {
        let env = test_env();
        let recs = env.model("product.product").browse(vec![Id::Db(1)]);
        recs.update_cache(vals! {"base_unit_count": -1.0}, false).await.unwrap();
        let err = fn_of("_check_base_unit_count")(&recs, &[], &Object::new(), &mut no_ctx())
            .await
            .unwrap_err();
        assert!(
            format!("{err}").contains("The value of Base Unit Count must be greater than 0."),
            "unexpected error: {err}"
        );
        // a non-negative count passes
        recs.update_cache(vals! {"base_unit_count": 1.0}, false).await.unwrap();
        fn_of("_check_base_unit_count")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
    }

    #[tokio::test]
    async fn test_get_invoice_policy_and_barcode_search_domain() {
        let env = test_env();
        let recs = env.model("product.product").browse(vec![Id::Db(1)]);
        let ret = fn_of("_get_invoice_policy")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(super::ret_value(ret, "_get_invoice_policy").unwrap(), v!(false));
        // Python: `domain = [('barcode', 'in', barcodes)];
        //     if company_id: domain.append(('company_id', 'in', (False, company_id)))`
        let ret = fn_of("_get_barcode_search_domain")(&recs, &[v!(["A1", "A2"]), v!(7)], &Object::new(), &mut no_ctx())
            .await
            .unwrap();
        assert_eq!(
            super::ret_value(ret, "_get_barcode_search_domain").unwrap(),
            v!([v!(["barcode", "in", v!(["A1", "A2"])]), v!(["company_id", "in", Value::Tuple(vec![v!(false), v!(7)])])])
        );
        // no company: no company clause
        let ret = fn_of("_get_barcode_search_domain")(&recs, &[v!(["A1"]), v!(false)], &Object::new(), &mut no_ctx())
            .await
            .unwrap();
        assert_eq!(
            super::ret_value(ret, "_get_barcode_search_domain").unwrap(),
            v!([v!(["barcode", "in", v!(["A1"])])])
        );
    }

    #[tokio::test]
    async fn test_get_product_multiline_description_sale() {
        let env = test_env();
        let recs = env.model("product.product").browse(vec![Id::Db(1)]);
        recs
            .update_cache(
                vals! {"display_name": "[A1] Desk", "description_sale": "A nice desk"},
                false,
            )
            .await
            .unwrap();
        let ret = fn_of("get_product_multiline_description_sale")(&recs, &[], &Object::new(), &mut no_ctx())
            .await
            .unwrap();
        assert_eq!(
            super::ret_value(ret, "get_product_multiline_description_sale").unwrap(),
            v!("[A1] Desk\nA nice desk")
        );
        // `with_display_name=False`: only the description
        let ret = fn_of("get_product_multiline_description_sale")(
            &recs,
            &[v!(false)],
            &Object::new(),
            &mut no_ctx(),
        )
        .await
        .unwrap();
        assert_eq!(
            super::ret_value(ret, "get_product_multiline_description_sale").unwrap(),
            v!("A nice desk")
        );
        // no description: just the display name
        recs.update_cache(vals! {"description_sale": false}, false).await.unwrap();
        let ret = fn_of("get_product_multiline_description_sale")(&recs, &[], &Object::new(), &mut no_ctx())
            .await
            .unwrap();
        assert_eq!(
            super::ret_value(ret, "get_product_multiline_description_sale").unwrap(),
            v!("[A1] Desk")
        );
    }

    #[tokio::test]
    async fn test_onchange_standard_price_rejects_negative() {
        let env = test_env();
        let recs = env.model("product.product").browse(vec![Id::Db(1)]);
        recs.update_cache(vals! {"standard_price": -1.0}, false).await.unwrap();
        let err = fn_of("_onchange_standard_price")(&recs, &[], &Object::new(), &mut no_ctx())
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("The cost of a product can't be negative."), "unexpected: {err}");
        recs.update_cache(vals! {"standard_price": 1.0}, false).await.unwrap();
        fn_of("_onchange_standard_price")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
    }

    #[tokio::test]
    async fn test_compute_quantities_sets_zero_for_non_storable() {
        let env = test_env();
        let recs = env.model("product.product").browse(vec![Id::New(NewId::new())]);
        // a service product: filtered out, the four quantities stay 0
        recs.update_cache(vals! {"type": "service", "is_storable": false}, false).await.unwrap();
        fn_of("_compute_quantities")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(recs.get("virtual_available").await.unwrap(), v!(0.0));
        assert_eq!(recs.get("incoming_qty").await.unwrap(), v!(0.0));
        assert_eq!(recs.get("outgoing_qty").await.unwrap(), v!(0.0));
        assert_eq!(recs.get("free_qty").await.unwrap(), v!(0.0));
    }

    #[tokio::test]
    async fn test_compute_forecasted_without_stock() {
        let env = test_env();
        let recs = env.model("product.product").browse(vec![Id::New(NewId::new())]);
        recs.update_cache(vals! {"qty_available": 12.0}, false).await.unwrap();
        let ret = fn_of("_compute_forecasted_without_stock")(&recs, &[], &Object::new(), &mut no_ctx())
            .await
            .unwrap();
        let forecast = super::ret_object(ret, "_compute_forecasted_without_stock").unwrap();
        // the `NewId` has no decimal id: Python's `forecast[product.id]` would
        // key on the new-id object; the port keys on its string form
        let Some((_, vals)) = forecast.iter().next().and_then(|(k, v)| Some((k.clone(), v.as_object()?.clone()))) else {
            panic!("the forecast dict is empty");
        };
        assert_eq!(vals.get("virtual_available"), Some(&v!(12.0)));
        assert_eq!(vals.get("incoming_qty"), Some(&v!(0)));
        assert_eq!(vals.get("outgoing_qty"), Some(&v!(0)));
    }
}
