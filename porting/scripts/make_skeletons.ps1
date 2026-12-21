# Creates the odoo-tools and odoo-domain crate skeletons (idempotent: existing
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
    @('pdf\mod.rs', 'odoo/tools/pdf/__init__.py', 'tools-g'),
    @('pdf\incremental_pdf_merge.rs', 'odoo/tools/pdf/incremental_pdf_merge.py', 'tools-g'),
    @('pdf\incremental_writer.rs', 'odoo/tools/pdf/incremental_writer.py', 'tools-g'),
    @('pdf\constants.rs', 'odoo/tools/pdf/constants.py', 'tools-g'),
    @('pdf\signature.rs', 'odoo/tools/pdf/signature.py', 'tools-g'),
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

$domain = 'crates\core\odoo-domain'
Write-IfMissing (Join-Path $domain 'Cargo.toml') @'
[package]
name = "odoo-domain"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true
description = "Port of odoo/orm/domains.py: search domains"

[lints]
workspace = true

[dependencies]
odoo = { path = "../odoo" }
odoo-tools = { path = "../odoo-tools" }
'@
Write-IfMissing (Join-Path $domain 'src\lib.rs') @'
//! Port of `odoo/orm/domains.py` (unit: domain): search domains — parsing,
//! normalisation, optimisation, evaluation and filtering.
//!
//! STATUS: not started.
'@
"done"
