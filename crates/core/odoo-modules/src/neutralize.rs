//! Port of `odoo/modules/neutralize.py` (unit: modules-graph): the
//! neutralization of a database, module by module.

use std::io::Read as _;

use indexmap::IndexMap;
use odoo::prelude::*;
use odoo::sql_db;
use odoo_tools::misc::{file_open, topological_sort};

/// Return the installed modules, each one after the modules it depends
/// on, so that the neutralization of a module can rely on the neutralization
/// of its dependencies, and refine it.
pub async fn get_installed_modules(cursor: &sql_db::Cursor) -> OdooResult<Vec<String>> {
    // psycopg2 receives the query without parameters and sends it as is
    cursor
        .execute_raw(
            r#"
        SELECT m.name, ARRAY_AGG(d.name ORDER BY d.name) FILTER (WHERE d.name IS NOT NULL)
          FROM ir_module_module m
     LEFT JOIN ir_module_module_dependency d ON d.module_id = m.id
         WHERE m.state IN ('installed', 'to upgrade', 'to remove')
      GROUP BY m.name
      ORDER BY m.name
    "#,
        )
        .await?;
    let mut elems: IndexMap<String, Vec<String>> = IndexMap::new();
    for row in cursor.fetchall().await? {
        let mut row = row.into_iter();
        let name = row
            .next()
            .and_then(|value| value.as_str().map(str::to_string))
            .ok_or_else(|| OdooError::internal("expected a string module name"))?;
        // `dependencies or ()` — the FILTER makes the aggregate NULL when the
        // module has no dependency
        let dependencies: Vec<String> = row
            .next()
            .and_then(|value| value.as_array().cloned())
            .map(|items| {
                items.iter().filter_map(|item| item.as_str().map(str::to_string)).collect()
            })
            .unwrap_or_default();
        elems.insert(name, dependencies);
    }
    Ok(topological_sort(&elems))
}

/// The neutralization SQL of each module (`<module>/data/neutralize.sql`),
/// skipped when the module ships none. Python returns a generator; the Rust
/// iterator yields the queries, read errors included (`FileNotFoundError` on
/// the open is suppressed, like `contextlib.suppress`).
pub fn get_neutralization_queries<'a>(modules: &'a [String]) -> impl Iterator<Item = OdooResult<String>> + 'a {
    // neutralization for each module
    modules.iter().filter_map(move |module| {
        let filename = format!("{module}/data/neutralize.sql");
        // with suppress(FileNotFoundError)
        let Ok(mut file) = file_open(&filename, "r", &[], &[]) else {
            return None;
        };
        let mut query = String::new();
        Some(file.read_to_string(&mut query).map_err(OdooError::from).map(|_| query.trim().to_string()))
    })
}

/// Neutralize a database: run the neutralization queries of every installed
/// module, dependencies first.
pub async fn neutralize_database(cursor: &sql_db::Cursor) -> OdooResult<()> {
    let installed_modules = get_installed_modules(cursor).await?;
    for query in get_neutralization_queries(&installed_modules) {
        // the neutralization SQL files hold raw SQL: Python calls
        // `cursor.execute(query)` with no parameter, i.e. without
        // interpolation, so the statements are sent as they are
        cursor.execute_raw(query?).await?;
    }
    log::info!("Neutralization finished");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module::tests::{AddonsPathGuard, FS_TESTS_LOCK};

    /// get_neutralization_queries reads `<module>/data/neutralize.sql`
    /// through the addons paths; modules without the file are skipped.
    #[test]
    fn neutralization_queries_of_available_modules() {
        let _lock = FS_TESTS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let addons_dir = tempfile::tempdir().unwrap();
        let _guard = AddonsPathGuard::push(addons_dir.path());

        // a module with a neutralization file, one without
        let with_sql = addons_dir.path().join("zz_sql_neutralize_test").join("data");
        std::fs::create_dir_all(&with_sql).unwrap();
        std::fs::write(with_sql.join("neutralize.sql"), "UPDATE res_partner SET email = 'x';\n\n").unwrap();
        let without_sql = addons_dir.path().join("zz_nosql_neutralize_test").join("data");
        std::fs::create_dir_all(&without_sql).unwrap();

        let modules =
            vec!["zz_nosql_neutralize_test".to_string(), "zz_sql_neutralize_test".to_string()];
        let queries: Vec<String> = get_neutralization_queries(&modules)
            .map(|query| query.unwrap())
            .collect();
        // the module without the file is suppressed, the other one is
        // stripped (`file.read().strip()`)
        assert_eq!(queries, vec!["UPDATE res_partner SET email = 'x';".to_string()]);
    }

    /// A read error on an existing neutralization file is raised, not
    /// suppressed (Python: `file.read()` sits outside the suppress).
    #[test]
    fn neutralization_query_read_error_is_raised() {
        let _lock = FS_TESTS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let addons_dir = tempfile::tempdir().unwrap();
        let _guard = AddonsPathGuard::push(addons_dir.path());

        let data_dir = addons_dir.path().join("zz_bad_neutralize_test").join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::write(data_dir.join("neutralize.sql"), [0xff, 0xfe, 0xfd]).unwrap();

        let modules = vec!["zz_bad_neutralize_test".to_string()];
        let results: Vec<OdooResult<String>> = get_neutralization_queries(&modules).collect();
        assert_eq!(results.len(), 1);
        assert!(results[0].is_err());
    }
}
