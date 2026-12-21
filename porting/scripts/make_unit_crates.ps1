# Generates one standalone scratch crate per porting unit under
# porting/tmp/units/<unit>/ (gitignored). A unit crate compiles ONLY that unit's
# files (through #[path]) plus the crates it depends on, so agents working in
# parallel on the same real crate can verify their own code while the other
# units are still incomplete. Use them with `u.cmd <unit> check` / `u.cmd <unit> test`.
#
# A unit entry has:
#   Crate     the real crate directory (relative to the repo root)
#   Modules   the top-level modules the unit owns (compiled, and edited by it)
#   Includes  modules it is built on, compiled read-only:
#               '<module>'            a module of the same crate (another unit)
#               '<crate dir>/<module>' a module of another crate that is not ready
#                                     as a whole. Such modules are put into a
#                                     "shim" package (porting/tmp/units/<unit>/
#                                     deps/<crate dir>/) carrying the real crate's
#                                     name, so `odoo_orm::x` paths resolve here
#                                     exactly as they do in the real crate.
#   Without   crates (dir names) not to depend on (must be covered by shims or
#             not needed)
#
# Idempotent: re-run after adding a unit. Cargo.toml, Cargo.lock, src/lib.rs and
# deps/ are rewritten; target/ directories are left alone.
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

$ormBase = @('identifiers', 'types', 'utils', 'commands', 'domains', 'query')
$ormCore = @('decorators', 'method', 'records', 'model_class', 'registry', 'environments', 'cache', 'table_objects', 'fields', 'addon')
$ormFoundation = $ormBase + $ormCore
# the odoo-orm modules above, as seen from the crates that depend on odoo-orm
$ormShim = @($ormFoundation | ForEach-Object { "odoo-orm/$_" })
$httpCore = @('root', 'requestlib', 'response', 'stream', 'facade')
# The contract types of routing_map.rs, dispatcher.rs and session.rs (Route,
# Dispatcher, Session) are read-only includes of http-core: Request stores
# them; the units owning the files port the rest around them.
$httpContracts = @('dispatcher', 'session', 'routing_map')
$httpShim = @($httpCore + $httpContracts | ForEach-Object { "odoo-http/$_" })
# The crates above odoo-http / odoo-modules are not ready as a whole: the
# units of odoo-service and odoo-tests go without them (and say so with todo!()).
$above = @('odoo-orm', 'odoo-http', 'odoo-modules')
$testsCore = @('loader', 'suite', 'tag_selector', 'result')
$testsCase = @('case', 'test_cursor', 'test_module_operations', 'reports', 'shell')
$Units = [ordered]@{
    'tools-a' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('misc', 'func', 'facade') }
    'tools-b' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('constants', 'urls', 'lru', 'binary', 'json', 'i18n', 'appdirs', 'osutil', 'which', 'mimetypes', 'parse_version') }
    'tools-c' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('safe_eval') }
    'tools-d' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('sql', 'set_expression', 'float_utils', 'date_utils', 'intervals') }
    'tools-e' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('mail', 'partner_identifiers', 'partner_identifier_validation', 'bank_account_number', 'barcode') }
    'tools-f' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('image', 'xml_utils', 'template_inheritance', 'view_validation', 'rendering_tools') }
    'tools-g' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('profiler', 'speedscope', 'cloc', 'business_data', 'api_key', 'duplicate', 'js_transpiler', 'sourcemap_generator', 'useragents', 'send_file') }
    'tools-h' = @{ Crate = 'crates/core/odoo-tools'; Modules = @('pdf') }
    # ---- odoo-orm: every unit is built on identifiers/types/utils/commands (orm-domain)
    # and decorators/method/records/model_class/registry/environments/cache/
    # table_objects/fields/addon (orm-core), and on the odoo-tools crate itself.
    'orm-domain' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('identifiers', 'types', 'utils', 'commands', 'domains', 'query') }
    'orm-core' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('decorators', 'method', 'records', 'model_class', 'registry', 'environments', 'cache', 'table_objects', 'fields', 'addon'); Includes = $ormBase }
    'orm-fields-1' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('fields_numeric', 'fields_textual', 'fields_temporal', 'fields_misc', 'fields_selection', 'fields_reference'); Includes = $ormFoundation }
    'orm-fields-2' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('fields_relational', 'fields_binary', 'fields_properties'); Includes = $ormFoundation }
    'orm-records' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('models', 'models_recordset', 'models_recompute', 'models_misc'); Includes = $ormFoundation }
    'orm-crud' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('models_write', 'models_create', 'models_copy', 'models_schema'); Includes = $ormFoundation }
    'orm-read' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('models_read', 'models_defaults', 'models_display_name', 'models_translations', 'models_fields_access'); Includes = $ormFoundation }
    'orm-search' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('models_search', 'models_read_group', 'models_company'); Includes = $ormFoundation }
    'orm-access' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('models_access', 'models_onchange', 'models_import_export'); Includes = $ormFoundation }
    'orm-registry' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('model_classes', 'registry_setup', 'registry_init', 'models_transient', 'models_cached'); Includes = $ormFoundation }
    # ---- odoo-http, built on the odoo-orm foundation through a shim
    'http-core' = @{ Crate = 'crates/core/odoo-http'; Modules = $httpCore; Includes = $httpContracts + $ormShim; Without = @('odoo-orm') }
    'http-routing' = @{ Crate = 'crates/core/odoo-http'; Modules = @('routing_map', 'router'); Includes = $httpCore + $ormShim; Without = @('odoo-orm') }
    'http-dispatch' = @{ Crate = 'crates/core/odoo-http'; Modules = @('dispatcher', 'retrying', 'server_log'); Includes = $httpCore + @('routing_map') + $ormShim; Without = @('odoo-orm') }
    'http-session' = @{ Crate = 'crates/core/odoo-http'; Modules = @('session', 'geoip'); Includes = $httpCore + @('routing_map') + $ormShim; Without = @('odoo-orm') }
    'http-server' = @{ Crate = 'crates/core/odoo-http'; Modules = @('server'); Includes = $httpCore + @('routing_map', 'router', 'dispatcher', 'retrying', 'server_log', 'session', 'geoip') + $ormShim; Without = @('odoo-orm') }
    # ---- odoo-modules
    # (addon.rs is built on the whole ORM foundation, hence the full shim)
    'modules-graph' = @{ Crate = 'crates/core/odoo-modules'; Modules = @('module_graph', 'module', 'neutralize'); Includes = $ormShim; Without = @('odoo-orm') }
    'modules-db' = @{ Crate = 'crates/core/odoo-modules'; Modules = @('db'); Without = @('odoo-orm') }
    'modules-loading' = @{ Crate = 'crates/core/odoo-modules'; Modules = @('loading', 'migration'); Includes = @('module_graph', 'module', 'neutralize', 'db') + $ormShim; Without = @('odoo-orm') }
    'modules-convert' = @{ Crate = 'crates/core/odoo-modules'; Modules = @('convert'); Includes = $ormShim; Without = @('odoo-orm') }
    'modules-translate' = @{ Crate = 'crates/core/odoo-modules'; Modules = @('translate'); Includes = $ormShim; Without = @('odoo-orm') }
    'modules-translate-io' = @{ Crate = 'crates/core/odoo-modules'; Modules = @('translate_io'); Includes = $ormShim; Without = @('odoo-orm') }
    # ---- odoo-service, odoo-tests (built without the crates above odoo-http)
    'service-rpc' = @{ Crate = 'crates/core/odoo-service'; Modules = @('common', 'model'); Includes = $ormShim; Without = $above }
    'service-server' = @{ Crate = 'crates/core/odoo-service'; Modules = @('server'); Includes = $ormShim; Without = $above }
    'service-threaded' = @{ Crate = 'crates/core/odoo-service'; Modules = @('server_threaded'); Includes = $ormShim; Without = $above }
    'cli-base' = @{ Crate = 'crates/core/odoo-service'; Modules = @('cli_command', 'cli_help', 'cli_server', 'cli_start', 'cli_cloc', 'cli_deploy', 'cli_duplicate', 'cli_neutralize'); Includes = $ormShim; Without = $above }
    'cli-db' = @{ Crate = 'crates/core/odoo-service'; Modules = @('cli_db', 'cli_module', 'cli_shell', 'cli_scaffold'); Includes = @('cli_command') + $ormShim; Without = $above }
    'cli-dev' = @{ Crate = 'crates/core/odoo-service'; Modules = @('cli_i18n', 'cli_obfuscate', 'cli_upgrade_code'); Includes = @('cli_command') + $ormShim; Without = $above }
    'tests-core' = @{ Crate = 'crates/core/odoo-tests'; Modules = $testsCore; Includes = $ormShim; Without = $above }
    'tests-case' = @{ Crate = 'crates/core/odoo-tests'; Modules = $testsCase; Includes = $testsCore + $ormShim; Without = $above }
    'tests-form' = @{ Crate = 'crates/core/odoo-tests'; Modules = @('form'); Includes = $ormShim; Without = $above }
    'tests-common' = @{ Crate = 'crates/core/odoo-tests'; Modules = @('common'); Includes = $testsCore + $testsCase + $ormShim; Without = $above }
    'tests-http' = @{ Crate = 'crates/core/odoo-tests'; Modules = @('common_http'); Includes = $testsCore + $testsCase + @('common') + $httpShim; Without = $above }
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

function Read-CrateDependencies([string]$tomlPath, [int]$depth) {
    # list of @{ Name; Spec } for [dependencies] of a member crate, with
    # `workspace = true` entries replaced by the root specification and path
    # dependencies made relative to a manifest $depth levels below the repo root
    $spec = @()
    $inDeps = $false
    $crateDir = Split-Path -Parent $tomlPath
    $up = '../' * $depth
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
            $spec += @{ Name = $name; Spec = ('{ path = "' + $up + $rel + '" }') }
        }
    }
    return $spec
}

function Dependency-Lines([string]$crateRel, [int]$depth, [string]$unit, $skip, $shims, [string]$shimPrefix) {
    # [dependencies] lines of a crate for a scratch manifest $depth levels below
    # the repo root (4 for a unit crate, 6 for one of its shims under deps/);
    # crates covered by a shim point at the shim ($shimPrefix is the path prefix
    # of the shim directory, relative to that manifest)
    $lines = @()
    foreach ($dep in (Read-CrateDependencies (Join-Path $Root "$crateRel/Cargo.toml") $depth)) {
        if ($skip -contains $dep.Name) { continue }
        if ($shims.Contains($dep.Name)) { $lines += "$($dep.Name) = { path = `"$shimPrefix$($dep.Name)`" }"; continue }
        if (-not $dep.Spec) { throw "dependency $($dep.Name) of $unit is not in [workspace.dependencies]" }
        $lines += "$($dep.Name) = $($dep.Spec)"
    }
    return $lines
}

function Module-Lines([string]$crateRel, [string]$mod, [int]$levels) {
    # the #[path] attribute + declaration of one top-level module of a crate,
    # for a lib.rs $levels directories below the repo root
    $crateDir = Join-Path $Root $crateRel
    $file = Join-Path $crateDir "src/$mod.rs"
    $rel = "$crateRel/src/$mod.rs"
    if (-not (Test-Path -LiteralPath $file)) {
        $file = Join-Path $crateDir "src/$mod/mod.rs"
        $rel = "$crateRel/src/$mod/mod.rs"
        if (-not (Test-Path -LiteralPath $file)) { throw "module $mod not found in $crateRel" }
    }
    return @(("#[path = `"$('../' * $levels)$rel`"]"), ('pub mod ' + $mod.Replace('-', '_') + ';'))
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
    $crateRel = $info.Crate
    $unitDir = Join-Path $UnitsRoot $unit
    $srcDir = Join-Path $unitDir 'src'
    New-Item -ItemType Directory -Force -Path $srcDir | Out-Null

    # ---- which modules of which other crates go into a shim ------------------
    $skip = @($info.Without | Where-Object { $_ })
    $shims = [ordered]@{}
    $localIncludes = @()
    foreach ($mod in $info.Includes) {
        if ($mod.Contains('/')) {
            $other = $mod.Split('/')[0]
            if (-not $shims.Contains($other)) { $shims[$other] = @() }
            $shims[$other] += $mod.Split('/')[1]
        }
        else { $localIncludes += $mod }
    }

    # ---- the shim packages ----------------------------------------------------
    foreach ($other in $shims.Keys) {
        $shimDir = Join-Path $unitDir "deps/$other"
        $shimSrc = Join-Path $shimDir 'src'
        New-Item -ItemType Directory -Force -Path $shimSrc | Out-Null
        $shimRel = "crates/core/$other"
        # A member of the unit's workspace (not a workspace of its own): one
        # target/ directory and one Cargo.lock for the unit and all its shims.
        $shimManifest = @(
            '# GENERATED by porting/scripts/make_unit_crates.ps1 - do not edit.',
            "# Shim for crate `"$other`": only the modules unit $unit is built on, compiled",
            '# from the real sources, under the real crate name. Not committed.',
            '',
            '[package]',
            "name = `"$other`"",
            'version = "0.0.0"',
            'edition = "2021"',
            'publish = false',
            '',
            '[lib]',
            "name = `"$($other.Replace('-', '_'))`"",
            'path = "src/lib.rs"',
            '',
            '# Same as the real workspace: a dependency nobody uses yet is fine.',
            '[lints.cargo]',
            'unused_dependencies = "allow"',
            'unused_workspace_dependencies = "allow"',
            '',
            '[dependencies]',
            ((Dependency-Lines $shimRel 6 $unit $skip $shims '../') -join "`n"),
            ''
        )
        Set-Content -LiteralPath (Join-Path $shimDir 'Cargo.toml') -Value ($shimManifest -join "`n") -Encoding ASCII
        $shimLib = @(
            '// GENERATED by porting/scripts/make_unit_crates.ps1 - do not edit.',
            "// Shim of crate $other for porting unit `"$unit`".",
            ''
        )
        foreach ($mod in $shims[$other]) { $shimLib += (Module-Lines $shimRel $mod 7) }
        Set-Content -LiteralPath (Join-Path $shimSrc 'lib.rs') -Value ($shimLib -join "`n") -Encoding ASCII
    }

    # ---- the unit crate -------------------------------------------------------
    $workspaceLines = @('[workspace]')
    if ($shims.Count -gt 0) {
        $quoted = @($shims.Keys | ForEach-Object { '"deps/' + $_ + '"' })
        $workspaceLines += 'members = [' + ($quoted -join ', ') + ']'
    }
    $manifest = @(
        '# GENERATED by porting/scripts/make_unit_crates.ps1 - do not edit.',
        "# Scratch crate of porting unit `"$unit`": compiles only this unit's files of",
        "# $crateRel/src plus the crates it depends on. Its own workspace, so",
        '# that the real crate (still incomplete while units are ported in parallel) is',
        '# never built. Not committed.',
        ($workspaceLines -join "`n"),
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
        ((Dependency-Lines $crateRel 4 $unit $skip $shims '../deps/') -join "`n"),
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
    foreach ($mod in $info.Modules) { $lib += (Module-Lines $crateRel $mod 5) }
    if ($localIncludes.Count -gt 0) {
        $lib += ''
        $lib += '// Built on (other units of this crate; read-only here):'
        foreach ($mod in $localIncludes) { $lib += (Module-Lines $crateRel $mod 5) }
    }
    Set-Content -LiteralPath (Join-Path $srcDir 'lib.rs') -Value ($lib -join "`n") -Encoding ASCII
    $shimNote = ''
    if ($shims.Count -gt 0) { $shimNote = ' + shims: ' + (($shims.Keys | ForEach-Object { "$_ ($(@($shims[$_]).Count))" }) -join ', ') }
    Write-Host "unit $unit -> $($unitDir.Substring($Root.Length + 1)) ($(@($info.Modules).Count) modules)$shimNote"
}
