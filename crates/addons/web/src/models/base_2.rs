//! Port of `odoo/addons/web/models/models.py` lines 1300-2634 (unit web-base-2).
//!
//! The unit holds the second part of the `Base` abstract extension
//! (`class Base(models.AbstractModel): _inherit = 'base'`; the first part,
//! lines 36-1300, is unit web-base-1), the `res.company` extension and the
//! `RecordSnapshot` helper class used by `onchange`. It is split into
//! submodules by topic:
//!
//! - [`shared`]: the module constants, `get_lang` and the date helpers,
//! - [`read_group`]: `_web_read_group_format` and the groupby formatters,
//! - [`search_panel`]: the search-panel methods,
//! - [`onchange`]: `onchange_batch`, `onchange` and `web_override_translations`,
//! - [`snapshot`]: `RecordSnapshot`,
//! - [`res_company`]: the `res.company` extension.

#[path = "base_2/onchange.rs"]
pub mod onchange;
#[path = "base_2/read_group.rs"]
pub mod read_group;
#[path = "base_2/res_company.rs"]
pub mod res_company;
#[path = "base_2/search_panel.rs"]
pub mod search_panel;
#[path = "base_2/shared.rs"]
pub mod shared;
#[path = "base_2/snapshot.rs"]
pub mod snapshot;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

/// The second part of `Base` (`web.models.models.Base`): the abstract
/// extension of `base` carrying the webclient read-group, search-panel and
/// onchange methods defined at lines 1300-2634 of the Python file. The first
/// part of the extension is unit web-base-1; the methods of this part are
/// registered by a pure extension (`_inherit = 'base'`, no `_name`).
pub struct BasePart2;

/// `ResCompany` (`web.models.models.ResCompany`): the extension of
/// `res.company` keeping the company report style asset up to date.
pub struct ResCompany;

impl ModelDef for BasePart2 {
    fn module(&self) -> &'static str {
        "web"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["base"])
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_web_read_group_format", read_group::web_read_group_format),
            // Python returns a formatter *closure* from these two methods;
            // a closure cannot travel through a dynamic `call` (contract
            // §13), so the registered bodies are `todo!`s and the internal
            // callers use the free functions of `read_group`.
            Method::new("_web_read_group_groupby_formatter", read_group::web_read_group_groupby_formatter),
            Method::new(
                "_web_read_group_groupby_properties_formatter",
                read_group::web_read_group_groupby_properties_formatter,
            ),
            Method::new("read_progress_bar", read_group::read_progress_bar).model().readonly(),
            Method::new("_search_panel_field_image", search_panel::search_panel_field_image).model(),
            Method::new("_search_panel_domain_image", search_panel::search_panel_domain_image).model(),
            Method::new("_search_panel_global_counters", search_panel::search_panel_global_counters).model(),
            Method::new(
                "_search_panel_sanitized_parent_hierarchy",
                search_panel::search_panel_sanitized_parent_hierarchy,
            )
            .model(),
            Method::new("_search_panel_selection_range", search_panel::search_panel_selection_range).model(),
            Method::new("search_panel_select_range", search_panel::search_panel_select_range).model(),
            Method::new("search_panel_select_multi_range", search_panel::search_panel_select_multi_range).model(),
            Method::new("onchange_batch", onchange::onchange_batch).model(),
            Method::new("onchange", onchange::onchange),
            Method::new("web_override_translations", onchange::web_override_translations),
        ]
    }
}

impl ModelDef for ResCompany {
    fn module(&self) -> &'static str {
        "web"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.company"])
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("create", res_company::create).create_multi(),
            Method::new("write", res_company::write),
            Method::new("_get_asset_style_raw", res_company::get_asset_style_raw),
            Method::new("_update_asset_style", res_company::update_asset_style),
        ]
    }
}

/// The classes of this unit file, for `models::all()` (`RecordSnapshot` is a
/// plain Python class, not a model: it is ported as a struct in
/// [`snapshot`]).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(BasePart2), Arc::new(ResCompany)]
}

#[cfg(test)]
#[path = "base_2/test_util.rs"]
pub(crate) mod test_util;
