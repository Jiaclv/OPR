# Creates the odoo-tools and odoo-orm crate skeletons (idempotent: existing
# files are left alone). Run from the project root.
$ErrorActionPreference = 'Stop'
$utf8 = New-Object System.Text.UTF8Encoding $false
$tools = 'crates\core\odoo-tools'
$src = Join-Path $tools 'src'

function Write-IfMissing($path, $text) {
    if (-not (Test-Path -LiteralPath $path)) {
        $dir = Split-Path -Parent $path
        if ($dir -and -not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
        [System.IO.File]::WriteAllText($path, $text.Replace("`r`n", "`n"), $utf8)
        "created $path"
    }
}

Write-IfMissing (Join-Path $tools 'Cargo.toml') @'
[package]
name = "odoo-tools"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true
description = "Port of the odoo.tools package: the utilities that do not need the ORM"

[lints]
workspace = true

[dependencies]
odoo = { path = "../odoo" }
chrono = { workspace = true }
chrono-tz = { workspace = true }
indexmap = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }
regex = { workspace = true }
once_cell = { workspace = true }
uuid = { workspace = true }
rand = { workspace = true }
base64 = { workspace = true }
hex = { workspace = true }
sha1 = { workspace = true }
sha2 = { workspace = true }
md-5 = { workspace = true }
hmac = { workspace = true }
url = { workspace = true }
percent-encoding = { workspace = true }
form_urlencoded = { workspace = true }
urlencoding = { workspace = true }
log = { workspace = true }
itertools = { workspace = true }
walkdir = { workspace = true }
tempfile = { workspace = true }
fs2 = { workspace = true }
lru = { workspace = true }
encoding_rs = { workspace = true }
unicode-normalization = { workspace = true }
unidecode = { workspace = true }
quick-xml = { workspace = true }
roxmltree = { workspace = true }
scraper = { workspace = true }
ammonia = { workspace = true }
html-escape = { workspace = true }
csv = { workspace = true }
image = { workspace = true }
lopdf = { workspace = true }
reqwest = { workspace = true }
lettre = { workspace = true }
mail-parser = { workspace = true }
mime = { workspace = true }
mime_guess = { workspace = true }
bitflags = { workspace = true }
strum = { workspace = true }
tokio = { workspace = true }
whoami = { workspace = true }
rust_decimal = { workspace = true }
'@

# rust module file -> python file -> unit that owns it
$modules = @(
    @('misc.rs', 'odoo/tools/misc.py', 'tools-a'),
    @('func.rs', 'odoo/tools/func.py', 'tools-a'),
    @('facade.rs', 'odoo/tools/facade.py', 'tools-a'),
    @('constants.rs', 'odoo/tools/constants.py', 'tools-b'),
    @('urls.rs', 'odoo/tools/urls.py', 'tools-b'),
    @('lru.rs', 'odoo/tools/lru.py', 'tools-b'),
    @('binary.rs', 'odoo/tools/binary.py', 'tools-b'),
    @('json.rs', 'odoo/tools/json.py', 'tools-b'),
    @('i18n.rs', 'odoo/tools/i18n.py', 'tools-b'),
    @('appdirs.rs', 'odoo/tools/appdirs.py', 'tools-b'),
    @('osutil.rs', 'odoo/tools/osutil.py', 'tools-b'),
    @('which.rs', 'odoo/tools/which.py', 'tools-b'),
    @('mimetypes.rs', 'odoo/tools/mimetypes.py', 'tools-b'),
    @('parse_version.rs', 'odoo/tools/parse_version.py', 'tools-b'),
    @('safe_eval\mod.rs', 'odoo/tools/safe_eval/__init__.py', 'tools-c'),
    @('safe_eval\expression.rs', 'odoo/tools/safe_eval/expression.py', 'tools-c'),
    @('safe_eval\evaluation.rs', 'odoo/tools/safe_eval/evaluation.py', 'tools-c'),
    @('safe_eval\runtime.rs', 'odoo/tools/safe_eval/runtime.py', 'tools-c'),
    @('sql.rs', 'odoo/tools/sql.py', 'tools-d'),
    @('set_expression.rs', 'odoo/tools/set_expression.py', 'tools-d'),
    @('float_utils.rs', 'odoo/tools/float_utils.py', 'tools-d'),
    @('date_utils.rs', 'odoo/tools/date_utils.py', 'tools-d'),
    @('intervals.rs', 'odoo/tools/intervals.py', 'tools-d'),
    @('mail.rs', 'odoo/tools/mail.py', 'tools-e'),
    @('partner_identifiers.rs', 'odoo/tools/partner_identifiers.py', 'tools-e'),
    @('partner_identifier_validation.rs', 'odoo/tools/partner_identifier_validation.py', 'tools-e'),
    @('bank_account_number.rs', 'odoo/tools/bank_account_number.py', 'tools-e'),
    @('barcode.rs', 'odoo/tools/barcode.py', 'tools-e'),
    @('image.rs', 'odoo/tools/image.py', 'tools-f'),
    @('xml_utils.rs', 'odoo/tools/xml_utils.py', 'tools-f'),
    @('template_inheritance.rs', 'odoo/tools/template_inheritance.py', 'tools-f'),
    @('view_validation.rs', 'odoo/tools/view_validation.py', 'tools-f'),
    @('rendering_tools.rs', 'odoo/tools/rendering_tools.py', 'tools-f'),
    @('pdf\mod.rs', 'odoo/tools/pdf/__init__.py', 'tools-h'),
    @('pdf\incremental_pdf_merge.rs', 'odoo/tools/pdf/incremental_pdf_merge.py', 'tools-h'),
    @('pdf\incremental_writer.rs', 'odoo/tools/pdf/incremental_writer.py', 'tools-h'),
    @('pdf\constants.rs', 'odoo/tools/pdf/constants.py', 'tools-h'),
    @('pdf\signature.rs', 'odoo/tools/pdf/signature.py', 'tools-h'),
    @('profiler.rs', 'odoo/tools/profiler.py', 'tools-g'),
    @('speedscope.rs', 'odoo/tools/speedscope.py', 'tools-g'),
    @('cloc.rs', 'odoo/tools/cloc.py', 'tools-g'),
    @('business_data.rs', 'odoo/tools/business_data.py', 'tools-g'),
    @('api_key.rs', 'odoo/tools/api_key.py', 'tools-g'),
    @('duplicate.rs', 'odoo/tools/duplicate.py', 'tools-g'),
    @('js_transpiler.rs', 'odoo/tools/js_transpiler.py', 'tools-g'),
    @('sourcemap_generator.rs', 'odoo/tools/sourcemap_generator.py', 'tools-g'),
    @('useragents.rs', 'odoo/tools/_vendor/useragents.py', 'tools-g'),
    @('send_file.rs', 'odoo/tools/_vendor/send_file.py', 'tools-g')
)

$top = @()
foreach ($m in $modules) {
    $file = $m[0]; $py = $m[1]; $unit = $m[2]
    $parts = $file.Split('\')
    $name = $parts[-1].Replace('.rs', '')
    $text = "//! Port of ``$py`` (unit: $unit).`n`n//! STATUS: not started.`n"
    Write-IfMissing (Join-Path $src $file) $text
    if ($parts.Length -eq 1) { $top += "pub mod $name;" }
}
$mods = ($top | Sort-Object) -join "`n"
Write-IfMissing (Join-Path $src 'lib.rs') @"
//! Port of the ``odoo.tools`` package: the utilities that do not need the ORM.
//!
//! One Rust module per Python file (``odoo/tools/foo.py`` is ``odoo_tools::foo``).
//! ``tools/config.py`` and ``tools/parse_version.py`` live in the base crate
//! (``odoo::config``, ``odoo::parse_version``) because ``sql_db`` needs them;
//! ``tools/convert.py`` and ``tools/translate.py`` need the registry and live in
//! the ``odoo-modules`` crate.

$mods

pub use odoo::parse_version::parse_version;

/// Everything a port of code that uses ``odoo.tools`` usually imports.
pub mod prelude {
    pub use odoo::prelude::*;
}
"@

# ---- odoo-orm: all of odoo/orm (docs/ORM_DESIGN.md §2) ---------------------------
# rust module file -> python file -> unit that owns it. A Python file split
# between several units becomes one flat module per part (<file>_<part>).
$orm = 'crates\core\odoo-orm'
$ormSrc = Join-Path $orm 'src'
Write-IfMissing (Join-Path $orm 'Cargo.toml') @'
[package]
name = "odoo-orm"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true
description = "Port of the odoo.orm package: domains, fields, records, environments, registry, models"

[lints]
workspace = true

[dependencies]
odoo = { path = "../odoo" }
odoo-tools = { path = "../odoo-tools" }
chrono = { workspace = true }
chrono-tz = { workspace = true }
indexmap = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }
regex = { workspace = true }
once_cell = { workspace = true }
uuid = { workspace = true }
log = { workspace = true }
tokio = { workspace = true }
futures = { workspace = true }
itertools = { workspace = true }
lru = { workspace = true }
'@

$ormModules = @(
    @('identifiers.rs', 'odoo/orm/identifiers.py', 'orm-domain'),
    @('types.rs', 'odoo/orm/types.py', 'orm-domain'),
    @('utils.rs', 'odoo/orm/utils.py', 'orm-domain'),
    @('commands.rs', 'odoo/orm/commands.py', 'orm-domain'),
    @('domains.rs', 'odoo/orm/domains.py', 'orm-domain'),
    @('query.rs', 'odoo/orm/query.py', 'orm-domain'),
    @('decorators.rs', 'odoo/orm/decorators.py', 'orm-core'),
    @('method.rs', '(Rust only: the calling convention, docs/ORM_DESIGN.md section 5)', 'orm-core'),
    @('records.rs', '(Rust only: the Records type, docs/ORM_DESIGN.md section 6)', 'orm-core'),
    @('model_class.rs', '(Rust only: ModelClass declarations, docs/ORM_DESIGN.md section 3)', 'orm-core'),
    @('registry.rs', 'odoo/orm/registry.py (the Registry type; setup is in registry_setup.rs / registry_init.rs)', 'orm-core'),
    @('environments.rs', 'odoo/orm/environments.py', 'orm-core'),
    @('cache.rs', 'odoo/orm/cache.py', 'orm-core'),
    @('table_objects.rs', 'odoo/orm/table_objects.py', 'orm-core'),
    @('fields.rs', 'odoo/orm/fields.py (base class: FieldDef, FieldType, common parameters)', 'orm-core'),
    @('addon.rs', 'odoo/modules/module.py (metadata part: AddonDef, Manifest)', 'orm-core'),
    @('fields_numeric.rs', 'odoo/orm/fields_numeric.py', 'orm-fields-1'),
    @('fields_textual.rs', 'odoo/orm/fields_textual.py', 'orm-fields-1'),
    @('fields_temporal.rs', 'odoo/orm/fields_temporal.py', 'orm-fields-1'),
    @('fields_misc.rs', 'odoo/orm/fields_misc.py', 'orm-fields-1'),
    @('fields_selection.rs', 'odoo/orm/fields_selection.py', 'orm-fields-1'),
    @('fields_reference.rs', 'odoo/orm/fields_reference.py', 'orm-fields-1'),
    @('fields_relational.rs', 'odoo/orm/fields_relational.py', 'orm-fields-2'),
    @('fields_binary.rs', 'odoo/orm/fields_binary.py', 'orm-fields-2'),
    @('fields_properties.rs', 'odoo/orm/fields_properties.py', 'orm-fields-2'),
    @('models.rs', 'odoo/orm/models.py lines 363-520, 5358-5367, 6577-6590', 'orm-records'),
    @('models_recordset.rs', 'odoo/orm/models.py lines 5370-6275 (recordset operations)', 'orm-records'),
    @('models_recompute.rs', 'odoo/orm/models.py lines 6278-6488', 'orm-records'),
    @('models_misc.rs', 'odoo/orm/models.py lines 118-159, 552-709, 1299-1314, 5190-5239, 5284-5342', 'orm-records'),
    @('models_write.rs', 'odoo/orm/models.py lines 3660-4087, 5830-5833', 'orm-crud'),
    @('models_create.rs', 'odoo/orm/models.py lines 4090-4732', 'orm-crud'),
    @('models_copy.rs', 'odoo/orm/models.py lines 4965-5045', 'orm-crud'),
    @('models_schema.rs', 'odoo/orm/models.py lines 531-549, 2396-2645', 'orm-crud'),
    @('models_read.rs', 'odoo/orm/models.py lines 2798-2819, 3016-3339', 'orm-read'),
    @('models_defaults.rs', 'odoo/orm/models.py lines 1317-1412, 1625-1674', 'orm-read'),
    @('models_display_name.rs', 'odoo/orm/models.py lines 1504-1589', 'orm-read'),
    @('models_translations.rs', 'odoo/orm/models.py lines 2821-3014', 'orm-read'),
    @('models_fields_access.rs', 'odoo/orm/models.py lines 2677-2795', 'orm-read'),
    @('models_search.rs', 'odoo/orm/models.py lines 1416-1497, 1521-1622, 2380-2393, 4734-4953, 5048-5125, 5243-5282', 'orm-search'),
    @('models_read_group.rs', 'odoo/orm/models.py lines 118-129, 1677-2377', 'orm-search'),
    @('models_company.rs', 'odoo/orm/models.py lines 162-196, 3341-3441', 'orm-search'),
    @('models_access.rs', 'odoo/orm/models.py lines 199-225, 3445-3658', 'orm-access'),
    @('models_onchange.rs', 'odoo/orm/models.py lines 6494-6532', 'orm-access'),
    @('models_import_export.rs', 'odoo/orm/models.py lines 118-159, 711-1297', 'orm-access'),
    @('model_classes.rs', 'odoo/orm/model_classes.py', 'orm-registry'),
    @('registry_setup.rs', 'odoo/orm/registry.py (model and field setup, trigger trees)', 'orm-registry'),
    @('registry_init.rs', 'odoo/orm/registry.py (Registry::new, load, init_models, schema checks)', 'orm-registry'),
    @('models_transient.rs', 'odoo/orm/models_transient.py', 'orm-registry'),
    @('models_cached.rs', 'odoo/orm/models_cached.py', 'orm-registry')
)

$top = @()
foreach ($m in $ormModules) {
    $file = $m[0]; $py = $m[1]; $unit = $m[2]
    $name = $file.Replace('.rs', '')
    $text = "//! Port of ``$py`` (unit: $unit).`n`n//! STATUS: not started.`n"
    Write-IfMissing (Join-Path $ormSrc $file) $text
    $top += "pub mod $name;"
}
$mods = ($top | Sort-Object) -join "`n"
Write-IfMissing (Join-Path $ormSrc 'lib.rs') @"
//! Port of the ``odoo.orm`` package: domains, fields, records, environments,
//! registry, models. The contract between all of it and every model is
//! ``docs/ORM_DESIGN.md``; the calling convention is in ``method``.

$mods

/// Everything a port of a model usually imports.
pub mod prelude {
    pub use odoo::prelude::*;
}
"@
"done"
