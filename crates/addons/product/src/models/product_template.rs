//! Port of `odoo/addons/product/models/product_template.py` lines 1-1479
//! (unit product-mdl-product_template): the module constant and the head of
//! `class ProductTemplate(models.Model)` (`product.template`) — meta
//! attributes, every field and every method whose `def` lies between line 30
//! and line 1479.
//!
//! The methods of `product_template.py:1481-1900` are ported by the
//! `product_template_2.rs` unit. The bodies live in the submodules next to
//! this file: `basics` (defaults and the pricelist domains, :30-63),
//! `computes` (the simple computes, the barcode checks and the currencies,
//! :282-425), `variant_fields` (the template field <-> variant field
//! plumbing, :427-567), `uom_tooltip` (units, tooltips, onchanges, checks and
//! the base unit, :569-777), `crud` (load/create/write/archive/copy,
//! :780-956), `names` (display name, name_search and the action methods,
//! :958-1047), `pricing` (the price context and `_price_compute`,
//! :1049-1102), `variants` (the variant creation, :1104-1267) and `exclusions`
//! (the attribute exclusions, :1269-1479).
//!
//! Python class attributes kept beside `ModelMeta` (see the status file):
//! `_check_company_domain = models.check_company_domain_parent_of` is ported
//! as the registered override `_check_company_domain` (the Python class
//! attribute replaces the BaseModel method, so does the registration).

#[path = "product_template/shared.rs"]
pub mod shared;
#[path = "product_template/basics.rs"]
pub mod basics;
#[path = "product_template/computes.rs"]
pub mod computes;
#[path = "product_template/variant_fields.rs"]
pub mod variant_fields;
#[path = "product_template/uom_tooltip.rs"]
pub mod uom_tooltip;

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef, FloatDigits, IndexSpec, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::table_objects::TableObject;

/// `PRICE_CONTEXT_KEYS = ['pricelist', 'quantity', 'uom', 'date']`
/// (product_template.py:17): the context keys the price computations read.
pub const PRICE_CONTEXT_KEYS: &[&str] = &["pricelist", "quantity", "uom", "date"];

/// `class ProductTemplate(models.Model)` (product_template.py:20): the
/// abstract base representation of a product. It defines the generic
/// properties (name, category, price) that apply to all its variants. If a
/// product has no variations (like size/color), this acts as the main product
/// record.
pub struct ProductTemplate;

impl ModelDef for ProductTemplate {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            // `_inherit = ['mail.thread', 'mail.activity.mixin', 'image.mixin']`
            inherit: vec![
                "mail.thread".into(),
                "mail.activity.mixin".into(),
                "image.mixin".into(),
            ],
            ..ModelMeta::new("product.template")           // _name
                .description("Product")                     // _description
                .explanation(
                    "The abstract base representation of a product. It defines the generic \
                     properties (name, category, price) that apply to all its variants. If a \
                     product has no variations (like size/color), this acts as the main \
                     product record.",
                )                                           // _explanation
                .order("is_favorite desc, name")            // _order
                .check_company_auto(true)                   // _check_company_auto
                // `_is_favorite_index = models.Index("(is_favorite) WHERE
                // is_favorite IS TRUE")` (product_template.py:243)
                .index(TableObject::index(
                    "_is_favorite_index",
                    "(is_favorite) WHERE is_favorite IS TRUE",
                ))
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name")
                .string("Name")
                .index(IndexSpec::Trigram)                 // index='trigram'
                .required(true)
                .translate(true),
            FieldDef::integer("sequence")
                .string("Sequence")
                .default(v!(1))
                .help("Gives the sequence order when displaying a product list"),
            FieldDef::html("description").string("Description").translate(true),
            FieldDef::text("description_purchase").string("Purchase Description").translate(true),
            FieldDef::text("description_sale").string("Sales Description").translate(true).help(
                "A description of the Product that you want to communicate to your customers. \
                 This description will be copied to every Sales Order, Delivery Order and \
                 Customer Invoice/Credit Note",
            ),
            FieldDef::selection(
                "type",
                SelectionSpec::Static(vec![
                    ("consu".into(), "Goods".into()),
                    ("service".into(), "Service".into()),
                    ("combo".into(), "Combo".into()),
                ]),
            )
            .string("Product Type")
            .help(
                "Goods are tangible materials and merchandise you provide.\n\
                 A service is a non-material product you provide.",
            )
            .required(true)
            .default(v!("consu")),
            FieldDef::many2many("combo_ids", "product.combo", "", "", "")
                .string("Combo Choices")
                .check_company(true),
            FieldDef::selection(
                "service_tracking",
                SelectionSpec::Static(vec![("no".into(), "Nothing".into())]),
            )
            .string("Create on Order")
            .default(v!("no"))
            .compute("_compute_service_tracking")
            .required(true)
            .store(true)
            .readonly(false),
            FieldDef::many2one("categ_id", "product.category")
                .string("Product Category")
                .group_expand("_read_group_categ_id")
                .index(IndexSpec::BTreeNotNull)            // index='btree_not_null'
                .tracking(true)
                .check_company(true),
            FieldDef::many2one("currency_id", "res.currency")
                .string("Currency")
                .compute("_compute_currency_id")
                .compute_sql("_compute_sql_currency_id")
                .compute_sudo(true),
            FieldDef::many2one("cost_currency_id", "res.currency")
                .string("Cost Currency")
                .compute("_compute_cost_currency_id")
                .compute_sql("_compute_sql_cost_currency_id")
                .compute_sudo(true),
            // list_price: catalog price, user defined
            FieldDef::float("list_price")
                .string("Sales Price")
                .default(v!(1.0))
                .min_display_digits("Product Price")
                .tracking(true)
                .help("Price at which the product is sold to customers."),
            FieldDef::float("standard_price")
                .string("Cost")
                .compute("_compute_standard_price")
                .inverse("_set_standard_price")
                .search("_search_standard_price")
                .min_display_digits("Product Price")
                .groups("base.group_user")
                .help(
                    "Value of the product (automatically computed in AVCO).\n        \
                     Used to value the product when the purchase cost is not known (e.g. \
                     inventory adjustment).\n        Used to compute margins on sale orders.",
                ),
            FieldDef::boolean("is_storable")
                .string("Track Inventory")
                .store(true)
                .compute("_compute_is_storable")
                .readonly(false)
                .default(v!(false))
                .precompute(true)
                .tracking(true)
                .help("A storable product is a product for which you manage stock."),
            FieldDef::float("qty_available")
                .string("Quantity On Hand")
                .compute("_compute_quantities")
                .search("_search_qty_available")
                .inverse("_set_qty_available")
                .compute_sudo(false)
                .digits("Product Unit"),
            FieldDef::float("virtual_available")
                .string("Forecasted Quantity")
                .compute("_compute_quantities")
                .search("_search_virtual_available")
                .compute_sudo(false)
                .digits("Product Unit"),
            FieldDef::float("incoming_qty")
                .string("Incoming")
                .compute("_compute_quantities")
                .search("_search_incoming_qty")
                .compute_sudo(false)
                .digits("Product Unit"),
            FieldDef::float("outgoing_qty")
                .string("Outgoing")
                .compute("_compute_quantities")
                .search("_search_outgoing_qty")
                .compute_sudo(false)
                .digits("Product Unit"),
            FieldDef::float("free_qty")
                .string("Free To Use")
                .compute("_compute_quantities")
                .compute_sudo(false)
                .digits("Product Unit")
                .help("Quantity on hand minus outgoing quantity."),
            FieldDef::float("volume")
                .string("Volume")
                .compute("_compute_volume")
                .inverse("_set_volume")
                .digits("Volume")
                .store(true),
            FieldDef::char("volume_uom_name")
                .string("Volume unit of measure label")
                .compute("_compute_volume_uom_name"),
            FieldDef::float("weight")
                .string("Weight")
                .compute("_compute_weight")
                .digits("Stock Weight")
                .inverse("_set_weight")
                .store(true),
            FieldDef::char("weight_uom_name")
                .string("Weight unit of measure label")
                .compute("_compute_weight_uom_name"),
            FieldDef::boolean("sale_ok").string("Sales").default(v!(true)),
            FieldDef::boolean("purchase_ok")
                .string("Purchase")
                .default(v!(true))
                .compute("_compute_purchase_ok")
                .store(true)
                .readonly(false),
            FieldDef::many2one("uom_id", "uom.uom")
                .string("Unit")
                .tracking(true)
                .default("_default_uom_id")
                .required(true)
                .index(true)
                .help("Default unit of measure used for all stock operations."),
            FieldDef::many2many("uom_ids", "uom.uom", "", "", "")
                .string("Packagings")
                .help("Additional packagings for this product which can be used for sales")
                .domain("[('id', '!=', uom_id)]"),
            FieldDef::char("uom_name")
                .string("Unit Name")
                .related("uom_id.name")
                .readonly(true),
            FieldDef::many2one("company_id", "res.company").string("Company").index(true),
            FieldDef::one2many("seller_ids", "product.supplierinfo", "product_tmpl_id")
                .string("Vendors"),
            FieldDef::one2many("variant_seller_ids", "product.supplierinfo", "product_tmpl_id"),
            FieldDef::boolean("active")
                .string("Active")
                .default(v!(true))
                .help(
                    "If unchecked, it will allow you to hide the product without removing it.",
                ),
            FieldDef::integer("color").string("Color Index"),
            FieldDef::boolean("is_product_variant")
                .string("Is a product variant")
                .compute("_compute_is_product_variant"),
            FieldDef::one2many(
                "attribute_line_ids",
                "product.template.attribute.line",
                "product_tmpl_id",
            )
            .string("Product Attributes")
            .copy(true),
            FieldDef::many2many(
                "valid_product_template_attribute_line_ids",
                "product.template.attribute.line",
                "",
                "",
                "",
            )
            .compute("_compute_valid_product_template_attribute_line_ids")
            .string("Valid Product Attribute Lines"),
            FieldDef::char("import_attribute_values")
                .string("Product Values")
                .compute("_compute_import_attribute_values")
                .inverse("_inverse_import_attribute_values")
                .store(false)
                .copy(false),
            FieldDef::one2many("product_variant_ids", "product.product", "product_tmpl_id")
                .string("Products")
                .required(true),
            // performance: product_variant_id provides prefetching on the first
            // product variant only
            FieldDef::many2one("product_variant_id", "product.product")
                .string("Product")
                .compute("_compute_product_variant_id"),
            FieldDef::integer("product_variant_count")
                .string("# Product Variants")
                .compute("_compute_product_variant_count"),
            FieldDef::boolean("show_qty_update_button").compute("_compute_show_qty_update_button"),
            // related to display product product information if is_product_variant
            FieldDef::char("barcode")
                .string("Barcode")
                .compute("_compute_barcode")
                .inverse("_set_barcode")
                .store(true),
            FieldDef::char("default_code")
                .string("Internal Reference")
                .compute("_compute_default_code")
                .inverse("_set_default_code")
                .store(true),
            FieldDef::one2many(
                "pricelist_rule_ids",
                "product.pricelist.item",
                "product_tmpl_id",
            )
            .string("Pricelist Rules")
            // `domain=_domain_pricelist_rule_ids` — the callable domain form
            // (`DomainSpec::Callable`).
            .domain(DomainSpec::Callable(Arc::new(basics::_domain_pricelist_rule_ids))),
            FieldDef::one2many(
                "fixed_pricelist_rule_ids",
                "product.pricelist.item",
                "product_tmpl_id",
            )
            // `domain=_domain_fixed_pricelist_rule_ids` — the callable domain
            // form (`DomainSpec::Callable`).
            .domain(DomainSpec::Callable(Arc::new(basics::_domain_fixed_pricelist_rule_ids)))
            .copy(false),
            FieldDef::one2many("product_document_ids", "product.document", "res_id")
                .string("Documents")
                // `domain=lambda self: [('res_model', '=', self._name)]`
                .domain(DomainSpec::Callable(Arc::new(basics::product_document_ids_domain))),
            FieldDef::integer("product_document_count")
                .string("Documents Count")
                .compute("_compute_product_document_count"),
            FieldDef::boolean("can_image_1024_be_zoomed")
                .string("Can Image 1024 be zoomed")
                .compute("_compute_can_image_1024_be_zoomed")
                .store(true),
            FieldDef::boolean("has_configurable_attributes")
                .string("Is a configurable product")
                .compute("_compute_has_configurable_attributes")
                .store(true),
            FieldDef::boolean("is_dynamically_created")
                .string("Is Dynamically Created")
                .compute("_compute_is_dynamically_created"),
            FieldDef::char("product_tooltip").compute("_compute_product_tooltip"),
            FieldDef::boolean("is_favorite").string("Favorite"),
            FieldDef::many2many("product_tag_ids", "product.tag", "product_tag_product_template_rel", "", "")
                .string("Tags"),
            // Properties
            FieldDef::properties("product_properties")
                .string("Properties")
                .definition("categ_id.product_properties_definition")
                .copy(true),
            // UI
            FieldDef::boolean("show_sales_price_page").compute("_compute_show_sales_price_page"),
            FieldDef::float("base_unit_count")
                .string("Reference Unit")
                .help("Display base unit price. Set to 0 to hide it for this product.")
                .compute("_compute_base_unit_count")
                .inverse("_set_base_unit_count")
                .store(true)
                .required(true)
                .default(v!(0))
                // Python `digits=0`: force NUMERIC with unlimited precision, as
                // for `uom.uom.relative_factor`, to support very small ratios,
                // e.g. one unit in a box of 10000.
                .digits(FloatDigits::NoPrecision),
            FieldDef::many2one("base_unit_id", "product.base.unit")
                .string("Custom Unit of Measure")
                .help("Define a custom unit to display in the price per unit of measure field.")
                .compute("_compute_base_unit_id")
                .inverse("_set_base_unit_id")
                .store(true),
            FieldDef::monetary("base_unit_price", "currency_id")
                .string("Price Per Unit")
                .compute("_compute_base_unit_price"),
            FieldDef::char("base_unit_name")
                .compute("_compute_base_unit_name")
                .help(
                    "Displays the custom unit for the products if defined or the selected unit \
                     of measure otherwise.",
                ),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // `_check_company_domain = models.check_company_domain_parent_of`
            // (product_template.py:27) — the class attribute replaces the
            // BaseModel method, so does the registration.
            Method::new("_check_company_domain", basics::_check_company_domain),
            // === DEFAULTS AND THE PRICELIST DOMAINS (product_template.py:30-63,
            //     basics.rs) ===
            // @api.model
            Method::new("default_get", basics::default_get).model(),
            // @api.ormcache()
            Method::new("_default_uom_id", basics::_default_uom_id).model().ormcache("default", &[]),
            Method::new("_read_group_categ_id", basics::_read_group_categ_id),
            Method::new("_domain_pricelist_rule_ids", basics::_domain_pricelist_rule_ids),
            // @api.model
            Method::new("_domain_fixed_pricelist_rule_ids", basics::_domain_fixed_pricelist_rule_ids).model(),
            // === THE SIMPLE COMPUTES (product_template.py:282-332, computes.rs) ===
            // @api.depends('type')
            Method::new("_compute_service_tracking", computes::_compute_service_tracking).depends(&["type"]),
            Method::new("_compute_purchase_ok", computes::_compute_purchase_ok),
            Method::new("_compute_product_document_count", computes::_compute_product_document_count),
            // @api.depends('image_1920', 'image_1024')
            Method::new("_compute_can_image_1024_be_zoomed", computes::_compute_can_image_1024_be_zoomed)
                .depends(&["image_1920", "image_1024"]),
            // @api.depends('attribute_line_ids', 'attribute_line_ids.value_ids',
            //              'attribute_line_ids.attribute_id.create_variant',
            //              'attribute_line_ids.attribute_id.display_type',
            //              'attribute_line_ids.value_ids.is_custom')
            Method::new(
                "_compute_has_configurable_attributes",
                computes::_compute_has_configurable_attributes,
            )
            .depends(&[
                "attribute_line_ids",
                "attribute_line_ids.value_ids",
                "attribute_line_ids.attribute_id.create_variant",
                "attribute_line_ids.attribute_id.display_type",
                "attribute_line_ids.value_ids.is_custom",
            ]),
            // @api.depends('attribute_line_ids.attribute_id')
            Method::new("_compute_is_dynamically_created", computes::_compute_is_dynamically_created)
                .depends(&["attribute_line_ids.attribute_id"]),
            // @api.depends('product_variant_ids')
            Method::new("_compute_product_variant_id", computes::_compute_product_variant_id)
                .depends(&["product_variant_ids"]),
            // === THE BARCODE CHECKS (product_template.py:334-405, computes.rs) ===
            Method::new("_get_barcodes_by_company", computes::_get_barcodes_by_company),
            Method::new("_get_barcode_search_domain", computes::_get_barcode_search_domain),
            Method::new(
                "_check_duplicated_template_barcodes",
                computes::_check_duplicated_template_barcodes,
            ),
            Method::new(
                "_check_duplicated_variant_barcodes",
                computes::_check_duplicated_variant_barcodes,
            ),
            Method::new("_check_barcode_uniqueness", computes::_check_barcode_uniqueness),
            // === THE CURRENCIES (product_template.py:407-425, computes.rs) ===
            // @api.depends('company_id')
            Method::new("_compute_currency_id", computes::_compute_currency_id).depends(&["company_id"]),
            Method::new("_compute_sql_currency_id", computes::_compute_sql_currency_id),
            // @api.depends('company_id') / @api.depends_context('company')
            Method::new("_compute_cost_currency_id", computes::_compute_cost_currency_id)
                .depends(&["company_id"])
                .depends_context(&["company"]),
            Method::new("_compute_sql_cost_currency_id", computes::_compute_sql_cost_currency_id),
            // === THE TEMPLATE FIELD <-> VARIANT FIELD PLUMBING
            //     (product_template.py:427-473, variant_fields.rs) ===
            Method::new(
                "_compute_template_field_from_variant_field",
                variant_fields::_compute_template_field_from_variant_field,
            ),
            Method::new("_set_product_variant_field", variant_fields::_set_product_variant_field),
            // @api.depends_context('company') / @api.depends('product_variant_ids.standard_price')
            Method::new("_compute_standard_price", variant_fields::_compute_standard_price)
                .depends_context(&["company"])
                .depends(&["product_variant_ids.standard_price"]),
            Method::new("_set_standard_price", variant_fields::_set_standard_price),
            Method::new("_search_standard_price", variant_fields::_search_standard_price),
            // @api.depends('type')
            Method::new("_compute_is_storable", variant_fields::_compute_is_storable).depends(&["type"]),
            // @api.depends('product_variant_count', 'is_storable')
            Method::new("_compute_show_qty_update_button", variant_fields::_compute_show_qty_update_button)
                .depends(&["product_variant_count", "is_storable"]),
            Method::new("_compute_quantities", variant_fields::_compute_quantities),
            Method::new("_compute_quantities_dict", variant_fields::_compute_quantities_dict),
            Method::new("_search_qty_available", variant_fields::_search_qty_available),
            Method::new("_set_qty_available", variant_fields::_set_qty_available),
            Method::new("_search_incoming_qty", variant_fields::_search_incoming_qty),
            Method::new("_search_outgoing_qty", variant_fields::_search_outgoing_qty),
            Method::new("_search_virtual_available", variant_fields::_search_virtual_available),
            // @api.depends('product_variant_ids.volume')
            Method::new("_compute_volume", variant_fields::_compute_volume)
                .depends(&["product_variant_ids.volume"]),
            Method::new("_set_volume", variant_fields::_set_volume),
            // @api.depends('product_variant_ids.weight')
            Method::new("_compute_weight", variant_fields::_compute_weight)
                .depends(&["product_variant_ids.weight"]),
            Method::new("_set_weight", variant_fields::_set_weight),
            Method::new("_compute_is_product_variant", variant_fields::_compute_is_product_variant),
            // @api.depends('product_variant_ids.barcode', 'product_variant_ids.active')
            Method::new("_compute_barcode", variant_fields::_compute_barcode)
                .depends(&["product_variant_ids.barcode", "product_variant_ids.active"]),
            Method::new("_set_barcode", variant_fields::_set_barcode),
            // === UNITS, TOOLTIPS, ONCHANGES, CHECKS AND THE BASE UNIT
            //     (product_template.py:569-777, uom_tooltip.rs) ===
            // @api.depends('sale_ok')
            Method::new("_compute_show_sales_price_page", uom_tooltip::_compute_show_sales_price_page)
                .depends(&["sale_ok"]),
            // @api.model
            Method::new(
                "_get_weight_uom_id_from_ir_config_parameter",
                uom_tooltip::_get_weight_uom_id_from_ir_config_parameter,
            )
            .model(),
            // @api.model
            Method::new(
                "_get_length_uom_id_from_ir_config_parameter",
                uom_tooltip::_get_length_uom_id_from_ir_config_parameter,
            )
            .model(),
            // @api.model
            Method::new(
                "_get_volume_uom_id_from_ir_config_parameter",
                uom_tooltip::_get_volume_uom_id_from_ir_config_parameter,
            )
            .model(),
            // @api.model
            Method::new(
                "_get_weight_uom_name_from_ir_config_parameter",
                uom_tooltip::_get_weight_uom_name_from_ir_config_parameter,
            )
            .model(),
            // @api.model
            Method::new(
                "_get_length_uom_name_from_ir_config_parameter",
                uom_tooltip::_get_length_uom_name_from_ir_config_parameter,
            )
            .model(),
            // @api.model
            Method::new(
                "_get_volume_uom_name_from_ir_config_parameter",
                uom_tooltip::_get_volume_uom_name_from_ir_config_parameter,
            )
            .model(),
            // @api.depends('type')
            Method::new("_compute_weight_uom_name", uom_tooltip::_compute_weight_uom_name).depends(&["type"]),
            // @api.depends('type')
            Method::new("_compute_volume_uom_name", uom_tooltip::_compute_volume_uom_name).depends(&["type"]),
            // @api.depends('product_variant_ids.product_tmpl_id')
            Method::new("_compute_product_variant_count", uom_tooltip::_compute_product_variant_count)
                .depends(&["product_variant_ids.product_tmpl_id"]),
            // @api.onchange('standard_price')
            Method::new("_onchange_standard_price", uom_tooltip::_onchange_standard_price)
                .onchange(&["standard_price"]),
            // @api.onchange('default_code')
            Method::new("_onchange_default_code", uom_tooltip::_onchange_default_code)
                .onchange(&["default_code"]),
            // @api.depends('product_variant_ids.default_code')
            Method::new("_compute_default_code", uom_tooltip::_compute_default_code)
                .depends(&["product_variant_ids.default_code"]),
            Method::new("_set_default_code", uom_tooltip::_set_default_code),
            // @api.depends('type')
            Method::new("_compute_product_tooltip", uom_tooltip::_compute_product_tooltip).depends(&["type"]),
            Method::new("_prepare_tooltip", uom_tooltip::_prepare_tooltip),
            // @api.onchange('type')
            Method::new("_onchange_type", uom_tooltip::_onchange_type).onchange(&["type"]),
            // @api.onchange('uom_id')
            Method::new("_onchange_uom_id", uom_tooltip::_onchange_uom_id).onchange(&["uom_id"]),
            // @api.constrains('type', 'combo_ids')
            Method::new("_check_combo_ids_not_empty", uom_tooltip::_check_combo_ids_not_empty)
                .constrains(&["type", "combo_ids"]),
            // @api.constrains('type', 'combo_ids', 'sale_ok')
            Method::new("_check_sale_combo_ids", uom_tooltip::_check_sale_combo_ids)
                .constrains(&["type", "combo_ids", "sale_ok"]),
            Method::new("_get_related_fields_variant_template", uom_tooltip::_get_related_fields_variant_template),
            Method::new("_compute_import_attribute_values", uom_tooltip::_compute_import_attribute_values),
            Method::new("_inverse_import_attribute_values", uom_tooltip::_inverse_import_attribute_values),
            // @api.depends('product_variant_ids', 'product_variant_ids.base_unit_count')
            Method::new("_compute_base_unit_count", uom_tooltip::_compute_base_unit_count).depends(&[
                "product_variant_ids",
                "product_variant_ids.base_unit_count",
            ]),
            Method::new("_set_base_unit_count", uom_tooltip::_set_base_unit_count),
            // @api.depends('product_variant_ids', 'product_variant_ids.base_unit_count')
            Method::new("_compute_base_unit_id", uom_tooltip::_compute_base_unit_id).depends(&[
                "product_variant_ids",
                "product_variant_ids.base_unit_count",
            ]),
            Method::new("_set_base_unit_id", uom_tooltip::_set_base_unit_id),
            Method::new("_get_base_unit_price", uom_tooltip::_get_base_unit_price),
            // @api.depends('list_price', 'base_unit_count')
            Method::new("_compute_base_unit_price", uom_tooltip::_compute_base_unit_price)
                .depends(&["list_price", "base_unit_count"]),
            // @api.depends('uom_name', 'base_unit_id.name')
            Method::new("_compute_base_unit_name", uom_tooltip::_compute_base_unit_name)
                .depends(&["uom_name", "base_unit_id.name"]),
            // === LOAD / CREATE / WRITE / ARCHIVE / COPY
            //     (product_template.py:780-956, crud.rs) ===
            // @api.model
            Method::new("load", crud::load).model(),
            // @api.model_create_multi
            Method::new("create", crud::create).create_multi(),
            Method::new("write", crud::write),
            Method::new("action_archive", crud::action_archive),
            Method::new("copy", crud::copy),
            // === DISPLAY NAME, NAME_SEARCH AND THE ACTION METHODS
            //     (product_template.py:958-1047, names.rs) ===
            // @api.depends('name', 'default_code')
            // @api.depends_context('formatted_display_name', 'display_default_code')
            Method::new("_compute_display_name", names::_compute_display_name)
                .depends(&["name", "default_code"])
                .depends_context(&["formatted_display_name", "display_default_code"]),
            // @api.model
            Method::new("_search_display_name", names::_search_display_name).model(),
            // @api.model
            Method::new("name_search", names::name_search).model(),
            Method::new("action_open_label_layout", names::action_open_label_layout),
            // @api.readonly
            Method::new("action_open_documents", names::action_open_documents).readonly(),
            Method::new("action_open_packaging_barcodes", names::action_open_packaging_barcodes),
            // === THE PRICE CONTEXT AND _price_compute
            //     (product_template.py:1049-1102, pricing.rs) ===
            Method::new("_get_product_price_context", pricing::_get_product_price_context),
            Method::new("_get_attributes_extra_price", pricing::_get_attributes_extra_price),
            Method::new("_price_compute", pricing::_price_compute),
            // === THE VARIANT CREATION (product_template.py:1104-1267, variants.rs) ===
            Method::new("_create_variant_ids", variants::_create_variant_ids),
            Method::new("_prepare_variant_values", variants::_prepare_variant_values),
            Method::new("has_dynamic_attributes", variants::has_dynamic_attributes),
            // @api.depends('attribute_line_ids.value_ids')
            Method::new(
                "_compute_valid_product_template_attribute_line_ids",
                variants::_compute_valid_product_template_attribute_line_ids,
            )
            .depends(&["attribute_line_ids.value_ids"]),
            // === THE ATTRIBUTE EXCLUSIONS (product_template.py:1269-1479,
            //     exclusions.rs) ===
            Method::new("_get_possible_variants", exclusions::_get_possible_variants),
            Method::new("_get_attribute_exclusions", exclusions::_get_attribute_exclusions),
            // @api.model
            Method::new("_complete_inverse_exclusions", exclusions::_complete_inverse_exclusions).model(),
            Method::new("_get_own_attribute_exclusions", exclusions::_get_own_attribute_exclusions),
            Method::new("_get_mapped_attribute_names", exclusions::_get_mapped_attribute_names),
            Method::new(
                "_filter_combinations_impossible_by_config",
                exclusions::_filter_combinations_impossible_by_config,
            ),
            Method::new(
                "_is_combination_possible_by_config",
                exclusions::_is_combination_possible_by_config,
            ),
            Method::new("_is_combination_possible", exclusions::_is_combination_possible),
            Method::new("_get_variant_for_combination", exclusions::_get_variant_for_combination),
        ]
    }
}

#[path = "product_template/crud.rs"]
pub mod crud;
#[path = "product_template/names.rs"]
pub mod names;
#[path = "product_template/pricing.rs"]
pub mod pricing;
#[path = "product_template/variants.rs"]
pub mod variants;
#[path = "product_template/exclusions.rs"]
pub mod exclusions;

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ProductTemplate)]
}

#[cfg(test)]
#[path = "product_template/tests.rs"]
mod tests;
