# Generates one standalone scratch crate per porting unit under
# porting/tmp/units/<unit>/ (gitignored). A unit crate compiles ONLY that unit's
# files (through #[path]) plus the base crate, so agents working in parallel on
# the same real crate can verify their own code while the other units are still
# incomplete. Use them with `u.cmd <unit> check` / `u.cmd <unit> test`.
#
# Idempotent: re-run after adding a unit. Cargo.toml, Cargo.lock and src/lib.rs
# are rewritten; target/ directories are left alone.
#
#   make_unit_crates.cmd                 all units
#   make_unit_crates.cmd tools-e tools-f only these (use this while other units
#                                       are being worked on: rewriting their
#                                       manifest under their feet costs them a
#                                       rebuild)
param(
    [string]$Root = (Split-Path -Parent (Split-Path -Parent $PSScriptRoot)),
    [string]$Only = ''      # space/comma separated unit names; empty = all
)
$ErrorActionPreference = 'Stop'

# unit name -> crate directory (relative to the repo root), the top-level modules
# it owns (each `<name>.rs` or `<name>/mod.rs` under the crate's src/) and the
# modules of other units it is built on (compiled too, never edited by the unit).
# the odoo-tools modules that are complete and needed by the units below
$toolsReady = @('odoo-tools/constants', 'odoo-tools/which', 'odoo-tools/float_utils', 'odoo-tools/date_utils', 'odoo-tools/func', 'odoo-tools/misc', 'odoo-tools/lru', 'odoo-tools/sql', 'odoo-tools/safe_eval')
$ormBase = @('identifiers', 'types', 'utils', 'commands', 'domains', 'query')
$ormCore = @('decorators', 'method', 'records', 'model_class', 'registry', 'environments', 'cache', 'table_objects', 'fields', 'addon')
$ormFoundation = $ormBase + $ormCore
$Units = [ordered]@{
    'tools-a' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('misc', 'func', 'facade') }
    'tools-b' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('constants', 'urls', 'lru', 'binary', 'json', 'i18n', 'appdirs', 'osutil', 'which', 'mimetypes', 'parse_version') }
    'tools-c' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('safe_eval') }
    'tools-d' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('sql', 'set_expression', 'float_utils', 'date_utils', 'intervals') }
    'tools-e' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('mail', 'partner_identifiers', 'partner_identifier_validation', 'bank_account_number', 'barcode') }
    'tools-f' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('image', 'xml_utils', 'template_inheritance', 'view_validation', 'rendering_tools') }
    'tools-g' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('profiler', 'speedscope', 'cloc', 'business_data', 'api_key', 'duplicate', 'js_transpiler', 'sourcemap_generator', 'useragents', 'send_file') }
    'tools-h' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('pdf') }
    # 'orm-domain' is done in two steps: identifiers/types/utils/commands need only the
    # base crate; domains/query need odoo-tools, which is read here module by module
    # while the crate itself is still being ported (see orm-core below).
    'orm-domain' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('identifiers', 'types', 'utils', 'commands', 'domains', 'query'); Includes = @('odoo-tools/constants', 'odoo-tools/which', 'odoo-tools/float_utils', 'odoo-tools/date_utils', 'odoo-tools/func', 'odoo-tools/misc', 'odoo-tools/lru', 'odoo-tools/sql', 'odoo-tools/safe_eval'); Without = @('odoo-tools') }
    # orm-core is done in steps: step 1 (the unit below) declares the types; table_objects
    # depends on nothing of it and is ported on its own.
    'orm-tables' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('table_objects'); Includes = @('odoo-tools/constants', 'odoo-tools/which', 'odoo-tools/float_utils', 'odoo-tools/func', 'odoo-tools/misc', 'odoo-tools/lru', 'odoo-tools/sql'); Without = @('odoo-tools') }
    # While odoo-tools is not ready as a whole, orm-core is built on the tools
    # modules it needs, read-only (their own units are done or far enough).
    'orm-core' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('decorators', 'method', 'records', 'model_class', 'registry', 'environments', 'cache', 'table_objects', 'fields', 'addon'); Includes = $ormBase + @('odoo-tools/constants', 'odoo-tools/which', 'odoo-tools/float_utils', 'odoo-tools/func', 'odoo-tools/misc', 'odoo-tools/lru', 'odoo-tools/sql', 'odoo-tools/safe_eval'); Without = @('odoo-tools') }
    'orm-fields-1' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('fields_numeric', 'fields_textual', 'fields_temporal', 'fields_misc', 'fields_selection', 'fields_reference'); Includes = $ormFoundation }
    'orm-fields-2' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('fields_relational', 'fields_binary', 'fields_properties'); Includes = $ormFoundation }
    'orm-records' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('models', 'models_recordset', 'models_recompute', 'models_misc'); Includes = $ormFoundation }
    'orm-crud' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('models_write', 'models_create', 'models_copy', 'models_schema'); Includes = $ormFoundation }
    'orm-read' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('models_read', 'models_defaults', 'models_display_name', 'models_translations', 'models_fields_access'); Includes = $ormFoundation }
    'orm-search' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('models_search', 'models_read_group', 'models_company'); Includes = $ormFoundation }
    'orm-access' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('models_access', 'models_onchange', 'models_import_export'); Includes = $ormFoundation }
    'orm-registry' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('model_classes', 'registry_setup', 'registry_init', 'models_transient', 'models_cached'); Includes = $ormFoundation }
    'http-core' = @{ Crate = 'crates/core/odoo-http'; Modules = @('root', 'requestlib', 'response', 'stream', 'facade') }
    'http-routing' = @{ Crate = 'crates/core/odoo-http'; Modules = @('routing_map', 'router'); Includes = @('root', 'requestlib', 'response', 'stream', 'facade') }
    'http-dispatch' = @{ Crate = 'crates/core/odoo-http'; Modules = @('dispatcher', 'retrying', 'server_log'); Includes = @('root', 'requestlib', 'response', 'stream', 'facade') }
    'http-session' = @{ Crate = 'crates/core/odoo-http'; Modules = @('session', 'geoip'); Includes = @('root', 'requestlib', 'response', 'stream', 'facade') }
    'http-server' = @{ Crate = 'crates/core/odoo-http'; Modules = @('server'); Includes = @('root', 'requestlib', 'response', 'stream', 'facade', 'routing_map', 'router', 'dispatcher', 'retrying', 'server_log', 'session', 'geoip') }
    'modules-graph' = @{ Crate = 'crates/core/odoo-modules'; Modules = @('module_graph', 'module', 'neutralize') }
    'modules-db' = @{ Crate = 'crates/core/odoo-modules'; Modules = @('db'); Includes = $toolsReady; Without = @('odoo-tools', 'odoo-orm') }
    'modules-loading' = @{ Crate = 'crates/core/odoo-modules'; Modules = @('loading', 'migration'); Includes = @('module_graph', 'module', 'neutralize', 'db') }
    'modules-convert' = @{ Crate = 'crates/core/odoo-modules'; Modules = @('convert', 'translate') }
    'service-rpc' = @{ Crate = 'crates/core/odoo-service'; Modules = @('common', 'model') }
    'service-server' = @{ Crate = 'crates/core/odoo-service'; Modules = @('server') }
    'cli' = @{ Crate = 'crates/core/odoo-service'; Modules = @('cli_command', 'cli_cloc', 'cli_db', 'cli_deploy', 'cli_duplicate', 'cli_help', 'cli_i18n', 'cli_module', 'cli_neutralize', 'cli_obfuscate', 'cli_scaffold', 'cli_server', 'cli_shell', 'cli_start', 'cli_upgrade_code') }
    'tests' = @{ Crate = 'crates/core/odoo-tests'; Modules = @('case', 'common', 'form', 'loader', 'reports', 'result', 'shell', 'suite', 'tag_selector', 'test_cursor', 'test_module_operations') }
}

function Read-WorkspaceDependencies([string]$tomlPath) {
    # name -> dependency specification line of [workspace.dependencies] in the root Cargo.toml
    $deps = @{}
    $inDeps = $false
    foreach ($line in ((Get-Content -LiteralPath $tomlPath -Raw) -split "`r?`n")) {
        if ($line -match '^\s*\[') { $inDeps = ($line -match '^\s*\[workspace\.dependencies\]\s*$'); continue }
        if ($inDeps -and $line -match '^\s*([A-Za-z0-9_\-]+)\s*=\s*(.+?)\s*$') { $deps[$Matches[1]] = $Matches[2] }
    }
    return $deps
}

function Read-CrateDependencies([string]$tomlPath) {
    # list of @{ Name; Spec } for [dependencies] of a member crate, with
    # `workspace = true` entries replaced by the root specification and path
    # dependencies made relative to the repo root
    $spec = @()
    $inDeps = $false
    $crateDir = Split-Path -Parent $tomlPath
    foreach ($line in ((Get-Content -LiteralPath $tomlPath -Raw) -split "`r?`n")) {
        if ($line -match '^\s*\[') { $inDeps = ($line -match '^\s*\[dependencies\]\s*$'); continue }
        if (-not $inDeps) { continue }
        if ($line -match '^\s*([A-Za-z0-9_\-]+)\s*=\s*\{\s*workspace\s*=\s*true\s*\}') {
            $name = $Matches[1]
            $spec += @{ Name = $name; Spec = $WorkspaceDeps[$name] }
        }
        elseif ($line -match '^\s*([A-Za-z0-9_\-]+)\s*=\s*\{\s*path\s*=\s*"([^"]+)"') {
            $name = $Matches[1]
            $target = [System.IO.Path]::GetFullPath((Join-Path $crateDir $Matches[2]))
            $rel = $target.Substring($Root.Length).TrimStart('\', '/').Replace('\', '/')
            # porting/tmp/units/<unit>/ is four levels below the repo root
            $spec += @{ Name = $name; Spec = '{ path = "../../../../' + $rel + '" }' }
        }
    }
    return $spec
}

function Module-Lines([string]$crateDir, [string]$crate, [string]$mod) {
    # the #[path] attribute + declaration of one top-level module of the crate
    $file = Join-Path $crateDir "src/$mod.rs"
    $rel = "$crate/src/$mod.rs"
    if (-not (Test-Path -LiteralPath $file)) {
        $file = Join-Path $crateDir "src/$mod/mod.rs"
        $rel = "$crate/src/$mod/mod.rs"
        if (-not (Test-Path -LiteralPath $file)) { throw "module $mod not found in $crate" }
    }
    # #[path] is relative to the directory of src/lib.rs: five levels below the repo root
    return @("#[path = `"../../../../../$rel`"]", ('pub mod ' + $mod.Replace('-', '_') + ';'))
}

$WorkspaceDeps = Read-WorkspaceDependencies (Join-Path $Root 'Cargo.toml')
$UnitsRoot = Join-Path $Root 'porting/tmp/units'
New-Item -ItemType Directory -Force -Path $UnitsRoot | Out-Null

$UnitNames = @($Units.Keys)
$Selected = @($Only.Split(' ,') | Where-Object { $_ })
if ($Selected.Count -gt 0) {
    foreach ($name in $Selected) { if (-not $Units.Contains($name)) { throw "unknown unit '$name'" } }
    $UnitNames = $Selected
}

foreach ($unit in $UnitNames) {
    $info = $Units[$unit]
    $crateDir = Join-Path $Root $info.Crate
    $unitDir = Join-Path $UnitsRoot $unit
    $srcDir = Join-Path $unitDir 'src'
    New-Item -ItemType Directory -Force -Path $srcDir | Out-Null

    $depLines = @()
    $skip = @($info.Without | Where-Object { $_ })
    $depNames = @{}
    $depSpecs = @()
    # the unit's own crate, then every crate whose modules are included read-only:
    # their third-party dependencies must be there for those modules to compile
    $depSources = @($info.Crate)
    foreach ($mod in $info.Includes) { if ($mod.Contains('/')) { $depSources += "crates/core/$($mod.Split('/')[0])" } }
    foreach ($source in $depSources) {
        foreach ($dep in (Read-CrateDependencies (Join-Path $Root "$source/Cargo.toml"))) {
            if ($skip -contains $dep.Name) { continue }
            if ($depNames.ContainsKey($dep.Name)) { continue }
            if (-not $dep.Spec) { throw "dependency $($dep.Name) of $unit is not in [workspace.dependencies]" }
            $depNames[$dep.Name] = $true
            $depSpecs += "$($dep.Name) = $($dep.Spec)"
        }
    }
    $depLines = $depSpecs

    $manifest = @(
        '# GENERATED by porting/scripts/make_unit_crates.ps1 - do not edit.',
        "# Scratch crate of porting unit `"$unit`": compiles only this unit's files of",
        "# $($info.Crate)/src plus the crates it depends on. Its own workspace, so",
        '# that the real crate (still incomplete while units are ported in parallel) is',
        '# never built. Not committed.',
        '[workspace]',
        '',
        '[package]',
        "name = `"unit-$unit`"",
        'version = "0.0.0"',
        'edition = "2021"',
        'publish = false',
        '',
        '# No debug info: faster builds, smaller target/ directories.',
        '[profile.dev]',
        'debug = 0',
        '',
        '# Same as the real workspace: a dependency nobody uses yet is fine.',
        '[lints.cargo]',
        'unused_dependencies = "allow"',
        'unused_workspace_dependencies = "allow"',
        '',
        '[dependencies]',
        ($depLines -join "`n"),
        ''
    )
    Set-Content -LiteralPath (Join-Path $unitDir 'Cargo.toml') -Value ($manifest -join "`n") -Encoding ASCII

    # Same dependency versions as the real workspace.
    Copy-Item -LiteralPath (Join-Path $Root 'Cargo.lock') -Destination (Join-Path $unitDir 'Cargo.lock') -Force

    $lib = @(
        '// GENERATED by porting/scripts/make_unit_crates.ps1 - do not edit.',
        "// Scratch crate of porting unit `"$unit`".",
        ''
    )
    $lib += '// Owned by this unit:'
    foreach ($mod in $info.Modules) { $lib += (Module-Lines $crateDir $info.Crate $mod) }
    if ($info.Includes) {
        $lib += ''
        $lib += '// Built on (other units; read-only here):'
        $aliases = @{}
        foreach ($mod in $info.Includes) {
            if ($mod.Contains('/')) {
                # '<crate dir>/<module>': a module of another crate that is not
                # ready as a whole (the crate is then listed in Without)
                $other = $mod.Split('/')[0]
                $lib += (Module-Lines (Join-Path $Root "crates/core/$other") "crates/core/$other" $mod.Split('/')[1])
                $libName = $other.Replace('-', '_')
                if (-not $aliases.ContainsKey($libName)) { $aliases[$libName] = @() }
                $aliases[$libName] += $mod.Split('/')[1].Replace('-', '_')
            }
            else {
                $lib += (Module-Lines $crateDir $info.Crate $mod)
            }
        }
        # Alias modules so that `odoo_tools::x` / `odoo_orm::x` paths resolve here
        # exactly as they do in the real crate, without the real crate.
        foreach ($libName in $aliases.Keys) {
            $lib += ''
            $lib += "// The $libName crate, as far as this unit needs it:"
            $lib += "pub mod $libName {"
            foreach ($m in $aliases[$libName]) { $lib += "    pub use crate::$m;" }
            $lib += '}'
        }
    }
    Set-Content -LiteralPath (Join-Path $srcDir 'lib.rs') -Value ($lib -join "`n") -Encoding ASCII
    Write-Host "unit $unit -> $($unitDir.Substring($Root.Length + 1)) ($($info.Modules.Count) modules)"
}
