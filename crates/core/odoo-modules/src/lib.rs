//! Port of the odoo.modules package plus tools/convert.py and tools/translate.py: manifests, module graph, loading, migrations, databases
//!
//! STATUS: not started.

pub mod convert;
pub mod db;
pub mod loading;
pub mod migration;
pub mod module;
pub mod module_graph;
pub mod neutralize;
pub mod translate;
pub mod translate_io;

/// Everything a port of code in this layer usually imports.
pub mod prelude {
    pub use odoo::prelude::*;
}
