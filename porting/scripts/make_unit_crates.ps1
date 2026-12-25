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
#                                     exactly as they do in the real crate. A shim
#                                     is built on a snapshot of the crate's sources
#                                     at -SnapshotRef (HEAD by default), not on the
#                                     working tree: the units porting the crate are
#                                     editing it. Commit, then regenerate, to move
#                                     a shim to a newer state.
#   Without   crates (dir names) not to depend on (must be covered by shims or
#             not needed)
#   Siblings  (addon units, from a "built_on" list in the plan) files of the
#             unit's own crate the unit is built on, compiled read-only from a
#             snapshot ($SnapshotRef) under deps/local/ of the unit crate: like
#             the shims, commit the sibling unit and regenerate to move on.
#             'tools/<name>' is declared inside an inline `tools` module, so
#             `crate::tools::<name>` paths hold here and in the real crate.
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
    [string]$Only = '',      # space/comma separated unit names; empty = all
    [string]$SnapshotRef = 'HEAD'   # what the shim packages are built on (see below)
)
$ErrorActionPreference = 'Stop'

$ormBase = @('identifiers', 'types', 'utils', 'commands', 'domains', 'query')
# Rust keywords: a module file of that name is declared as a raw identifier
$RustKeywords = @('as','break','const','continue','crate','else','enum','extern','false','fn','for','if','impl','in','let','loop','match','mod','move','mut','pub','ref','return','static','struct','trait','true','type','unsafe','use','where','while','async','await','dyn','abstract','become','box','do','final','macro','override','priv','typeof','unsized','virtual','yield','try','gen')
$ormCore = @('decorators', 'method', 'records', 'model_class', 'registry', 'environments', 'cache', 'table_objects', 'fields', 'addon')
$ormFoundation = $ormBase + $ormCore
# The odoo-orm shim is the whole crate ('*': every module of its lib.rs at the
# snapshot ref). It used to be the foundation only, while the second wave was
# being ported; since the whole ORM is committed, registry.rs and the other
# foundation files use the wave-2 modules, so a smaller shim no longer compiles.
$ormShim = @('odoo-orm/*')
$httpCore = @('root', 'requestlib', 'response', 'stream', 'facade')
# The contract types of routing_map.rs, dispatcher.rs and session.rs (Route,
# Dispatcher, Session) are read-only includes of http-core: Request stores
# them; the units owning the files port the rest around them.
$httpContracts = @('dispatcher', 'session', 'routing_map')
# geoip is not a contract file, but session/mod.rs (unit http-session) uses it,
# so every shim that carries `session` must carry it too. router likewise:
# since 7109f3c2 stream.rs serves an addon static file through
# crate::router::root().get_static_file(..). ws (the websocket upgrade of the
# bus addon, 2026-12-25) only uses root and response, but the bus units call
# odoo_http::ws::upgrade_response.
$httpShim = @($httpCore + $httpContracts + @('geoip', 'router', 'ws') | ForEach-Object { "odoo-http/$_" })
# The crates above odoo-http / odoo-modules are not ready as a whole: the
# units of odoo-service and odoo-tests go without them (and say so with todo!()).
$above = @('odoo-orm', 'odoo-http', 'odoo-modules')
$testsCore = @('loader', 'suite', 'tag_selector', 'result')
$testsCase = @('case', 'test_cursor', 'test_module_operations', 'reports', 'shell')
# The second wave of odoo-orm units is built on the first one, on the live
# sources: fields_* (orm-fields-1/2) and models/recordset/recompute/misc
# (orm-records). 'orm-integration' owns all of it, to verify the union.
$ormFields = @('fields_numeric', 'fields_textual', 'fields_temporal', 'fields_misc', 'fields_selection', 'fields_reference', 'fields_relational', 'fields_binary', 'fields_properties')
$ormRecords = @('models', 'models_recordset', 'models_recompute', 'models_misc')
$ormBase2 = $ormFoundation + $ormFields + $ormRecords
# every module of odoo-orm (the crate's lib.rs at the snapshot ref): the same
# list as $ormShim, named for where it is meant (the addon units)
$ormFullShim = @('odoo-orm/*')
# The units of odoo/cli: the command table of cli_command.rs names every
# command, so each of them is built on all the files of the others.
$cliBase = @('cli_command', 'cli_help', 'cli_server', 'cli_start', 'cli_cloc', 'cli_deploy', 'cli_duplicate', 'cli_neutralize')
$cliDb = @('cli_db', 'cli_module', 'cli_shell', 'cli_scaffold')
$cliDev = @('cli_i18n', 'cli_obfuscate', 'cli_upgrade_code')

function Lib-Modules([string]$libPath) {
    # the `pub mod x;` names of a lib.rs, in order (an inline module such as the
    # prelude has no semicolon and is not a file)
    $names = @()
    foreach ($line in (Get-Content -LiteralPath $libPath)) {
        if ($line -match '^pub mod ([A-Za-z0-9_\-]+);') { $names += $Matches[1] }
    }
    return $names
}

function Crate-Modules([string]$crateRel) {
    # the `pub mod x;` names of a crate's lib.rs in the working tree
    return Lib-Modules (Join-Path $Root "$crateRel/src/lib.rs")
}
# ---- crate-level integration: every file of a crate in one unit, on the shims,
# for the integration pass once the units of the crate are in (their cross-unit
# todo!()s get resolved there)
$modulesAll = Crate-Modules 'crates/core/odoo-modules'
$serviceAll = Crate-Modules 'crates/core/odoo-service'
$testsAll = Crate-Modules 'crates/core/odoo-tests'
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
    'orm-integration' = @{ Crate = 'crates/core/odoo-orm'; Modules = $ormBase2 }
    'orm-crud' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('models_write', 'models_create', 'models_copy', 'models_schema'); Includes = $ormBase2 }
    'orm-read' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('models_read', 'models_defaults', 'models_display_name', 'models_translations', 'models_fields_access'); Includes = $ormBase2 }
    'orm-search' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('models_search', 'models_read_group', 'models_company'); Includes = $ormBase2 }
    'orm-access' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('models_access', 'models_onchange', 'models_import_export'); Includes = $ormBase2 }
    'orm-registry' = @{ Crate = 'crates/core/odoo-orm'; Modules = @('model_classes', 'registry_setup', 'registry_init', 'models_transient', 'models_cached'); Includes = $ormBase2 }
    # ---- odoo-http, built on the odoo-orm foundation through a shim
    'http-core' = @{ Crate = 'crates/core/odoo-http'; Modules = $httpCore; Includes = $httpContracts + $ormShim; Without = @('odoo-orm') }
    # each of the three units owning a contract file is built on the other two
    'http-routing' = @{ Crate = 'crates/core/odoo-http'; Modules = @('routing_map', 'router'); Includes = $httpCore + @('dispatcher', 'session') + $ormShim; Without = @('odoo-orm') }
    'http-dispatch' = @{ Crate = 'crates/core/odoo-http'; Modules = @('dispatcher', 'retrying', 'server_log'); Includes = $httpCore + @('session', 'routing_map') + $ormShim; Without = @('odoo-orm') }
    'http-session' = @{ Crate = 'crates/core/odoo-http'; Modules = @('session', 'geoip'); Includes = $httpCore + @('dispatcher', 'routing_map') + $ormShim; Without = @('odoo-orm') }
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
    'service-workers' = @{ Crate = 'crates/core/odoo-service'; Modules = @('server_workers'); Includes = @('server') + $ormShim; Without = $above }
    # the command table of cli_command.rs names every command: each cli unit is
    # built on all the files of the others
    'cli-base' = @{ Crate = 'crates/core/odoo-service'; Modules = $cliBase; Includes = $cliDb + $cliDev + $ormShim; Without = $above }
    'cli-db' = @{ Crate = 'crates/core/odoo-service'; Modules = $cliDb; Includes = $cliBase + $cliDev + $ormShim; Without = $above }
    'cli-dev' = @{ Crate = 'crates/core/odoo-service'; Modules = $cliDev; Includes = $cliBase + $cliDb + $ormShim; Without = $above }
    'tests-core' = @{ Crate = 'crates/core/odoo-tests'; Modules = $testsCore; Includes = $ormShim; Without = $above }
    'tests-case' = @{ Crate = 'crates/core/odoo-tests'; Modules = $testsCase; Includes = $testsCore + $ormShim; Without = $above }
    'tests-form' = @{ Crate = 'crates/core/odoo-tests'; Modules = @('form'); Includes = $ormShim; Without = $above }
    'tests-common' = @{ Crate = 'crates/core/odoo-tests'; Modules = @('common'); Includes = $testsCore + $testsCase + $ormShim; Without = $above }
    'tests-http' = @{ Crate = 'crates/core/odoo-tests'; Modules = @('common_http'); Includes = $testsCore + $testsCase + @('common') + $httpShim + $ormShim; Without = $above }
    'modules-integration' = @{ Crate = 'crates/core/odoo-modules'; Modules = $modulesAll; Includes = $ormFullShim; Without = $above }
    'service-integration' = @{ Crate = 'crates/core/odoo-service'; Modules = $serviceAll; Includes = @('odoo-http/*', 'odoo-modules/*') + $ormFullShim; Without = $above }
    'tests-integration' = @{ Crate = 'crates/core/odoo-tests'; Modules = $testsAll; Includes = @('odoo-http/*') + $ormFullShim; Without = $above }
}

# ---- addon crates: one unit per entry of a plan in porting/plans/<addon>.json
# (made by make_addon_units.py; a plan may name its addon with "addon" when an
# addon has several plans, e.g. web-models.json / web-controllers.json). An
# addon unit is built on the ORM shim (and on the odoo-http shim for
# controllers), without the crates that are not ready.
if (Test-Path -LiteralPath (Join-Path $Root 'porting/plans')) {
    foreach ($planFile in (Get-ChildItem -LiteralPath (Join-Path $Root 'porting/plans') -Filter '*.json')) {
        $plan = Get-Content -Raw -LiteralPath $planFile.FullName | ConvertFrom-Json
        # every addon unit gets both shims: models use odoo.http types too
        # (ir_binary, ir_http, ...), controllers the ORM
        $addonShim = $ormFullShim + $httpShim
        $addon = $planFile.BaseName
        if ($plan.PSObject.Properties.Name -contains 'addon') { $addon = $plan.addon }
        # the other addon crates this one depends on are not ready either
        $addonWithout = @($above)
        $addonManifest = Join-Path $Root "crates/addons/$addon/Cargo.toml"
        if (Test-Path -LiteralPath $addonManifest) {
            foreach ($line in ((Get-Content -LiteralPath $addonManifest -Raw) -split "`r?`n")) {
                if ($line -match '^\s*(odoo_addon_[A-Za-z0-9_\-]+)\s*=') { $addonWithout += $Matches[1] }
            }
        }
        $kind = ''
        if ($plan.PSObject.Properties.Name -contains 'kind') { $kind = [string]$plan.kind }
        # "built_on" (on the plan, or on one unit): sibling files of the same
        # crate the units are built on, e.g. mail-controllers.json lists
        # "tools/discuss" for the Store
        $planBuiltOn = @()
        if ($plan.PSObject.Properties.Name -contains 'built_on') { $planBuiltOn = @($plan.built_on) }
        foreach ($group in ($plan.units | Group-Object unit)) {
            $builtOn = $planBuiltOn
            if ($group.Group[0].PSObject.Properties.Name -contains 'built_on') { $builtOn = @($group.Group[0].built_on) }
            $Units[$group.Name] = @{
                Crate = "crates/addons/$addon"
                Modules = @($group.Group | ForEach-Object { $_.file })
                Includes = $addonShim
                Siblings = @($builtOn | Where-Object { $_ })
                Without = $addonWithout
                Kind = $kind
            }
        }
    }
}

# ---- crate units (`<addon>-integration`, named explicitly in -Only): a whole
# addon crate — its real lib.rs — on the shims, without the addon crates its
# code only calls dynamically. The crate-integration passes verify with
# `u.cmd <addon>-integration test` while the other addons are still being
# ported in unit crates (`c.cmd check -p odoo_addon_<addon>` needs every
# dependency crate to compile as a whole, which is only true later).
# The addon crates that compile and pass as whole crates today (c.cmd test, or
# their `<addon>-integration` unit: u.cmd test) - extend as crate units pass.
$integratedAddons = @('account', 'analytic', 'base', 'base_setup', 'digest', 'iap', 'utm', 'uom', 'web', 'web_tour')
foreach ($name in @($Only.Split(' ,') | Where-Object { $_ })) {
    if ($name -notmatch '^(.+)-integration$') { continue }
    $addon = $Matches[1]
    $crateDir = Join-Path $Root "crates/addons/$addon"
    if (-not (Test-Path -LiteralPath (Join-Path $crateDir 'src/lib.rs'))) { throw "no addon crate '$addon' for unit $name" }
    $without = @('odoo-orm', 'odoo-http')
    foreach ($line in ((Get-Content -LiteralPath (Join-Path $crateDir 'Cargo.toml') -Raw) -split "`r?`n")) {
        if ($line -match '^\s*odoo_addon_([A-Za-z0-9_\-]+)\s*=') {
            if ($integratedAddons -notcontains $Matches[1]) { $without += 'odoo_addon_' + $Matches[1] }
        }
    }
    if ($Units.Contains($name)) { throw "unit $name is a plan unit; a crate unit is called <addon>-integration" }
    $Units[$name] = @{ Crate = "crates/addons/$addon"; WholeCrate = $true; Includes = $ormFullShim + $httpShim; Without = $without }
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
        # a dependency with an explicit version (AGENTS.md rule 2) travels as it is
        elseif ($line -match '^\s*([A-Za-z0-9_\-]+)\s*=\s*("[^"]+"\s*)$') {
            $spec += @{ Name = $Matches[1]; Spec = $Matches[2].Trim() }
        }
    }
    return $spec
}

function Read-CrateDevDependencies([string]$tomlPath) {
    # the lines of [dev-dependencies] of a member crate, `workspace = true`
    # entries replaced by the root specification (for a whole-crate unit, which
    # runs the real crate's tests)
    $lines = @()
    $inDeps = $false
    foreach ($line in ((Get-Content -LiteralPath $tomlPath -Raw) -split "`r?`n")) {
        if ($line -match '^\s*\[') { $inDeps = ($line -match '^\s*\[dev-dependencies\]\s*$'); continue }
        if (-not $inDeps -or $line -notmatch '^\s*([A-Za-z0-9_\-]+)\s*=') { continue }
        $name = $Matches[1]
        if ($line -match '^\s*[A-Za-z0-9_\-]+\s*=\s*\{\s*workspace\s*=\s*true\s*\}') { $lines += "$name = $($WorkspaceDeps[$name])" }
        elseif ($line -notmatch '\{\s*path\s*=') { $lines += $line.Trim() }
    }
    return $lines
}

function Dependency-Lines([string]$crateRel, [int]$depth, [string]$unit, $skip, $shims, [string]$shimPrefix) {
    # [dependencies] lines of a crate for a scratch manifest $depth levels below
    # the repo root (4 for a unit crate, 6 for one of its shims under deps/);
    # crates covered by a shim point at the shim ($shimPrefix is the path prefix
    # of the shim directory, relative to that manifest)
    $lines = @()
    foreach ($dep in (Read-CrateDependencies (Join-Path $Root "$crateRel/Cargo.toml") $depth)) {
        # a crate covered by a shim is still a dependency: it points at the shim
        # (it is in `Without` too, so this must come before the skip)
        if ($shims.Contains($dep.Name)) { $lines += "$($dep.Name) = { path = `"$shimPrefix$($dep.Name)`" }"; continue }
        if ($skip -contains $dep.Name) { continue }
        if (-not $dep.Spec) { throw "dependency $($dep.Name) of $unit is not in [workspace.dependencies]" }
        $lines += "$($dep.Name) = $($dep.Spec)"
    }
    return $lines
}

function Module-Lines([string]$crateRel, [string]$mod, [int]$levels) {
    # the #[path] attribute + declaration of one module file of a crate —
    # 'name' (src/name.rs or src/name/mod.rs) or, for an addon crate,
    # 'dir/name' (src/dir/name.rs) — for a lib.rs $levels directories below the
    # repo root. A nested module file is declared at the root of the unit crate
    # (it must not use `super::` or `crate::` paths to sibling unit files).
    $rel = "$crateRel/src/$mod.rs"
    if (-not (Test-Path -LiteralPath (Join-Path $Root $rel))) {
        if ($mod.Contains('/')) { throw "module file $rel not found" }
        $rel = "$crateRel/src/$mod/mod.rs"
        if (-not (Test-Path -LiteralPath (Join-Path $Root $rel))) { throw "module $mod not found in $crateRel" }
    }
    $name = $mod.Split('/')[-1].Replace('-', '_')
    # a unit file named after a Rust keyword (sale/const.py) is a raw identifier
    if ($RustKeywords -contains $name) { $name = 'r#' + $name }
    return @(("#[path = `"$('../' * $levels)$rel`"]"), ('pub mod ' + $name + ';'))
}

function Unit-Module-Lines([string]$crateRel, $mods, [int]$levels, [string]$kind, $siblings = @(), [string]$siblingRoot = '') {
    # the lib.rs lines declaring the files of one addon unit. A tools unit
    # mirrors the real crate: its `tools/<name>` files are declared inside an
    # inline `tools` module, so the files of a multi-file unit reference each
    # other with the paths that also hold once the crate is integrated
    # (`crate::tools::<name>` for a file of tools/, `crate::<name>` for a file
    # of the root of the addon). The sibling files the unit is built on
    # ($siblings, snapshots under $siblingRoot) are declared the same way, in
    # the same `tools` block when they are files of tools/.
    $mods = @($mods | Where-Object { $_ })
    $lines = @()
    $inTools = @($mods | Where-Object { $_.StartsWith('tools/') })
    $rest = @($mods | Where-Object { -not $_.StartsWith('tools/') })
    foreach ($mod in $rest) { $lines += (Module-Lines $crateRel $mod $levels) }
    if ($kind -ne 'tools') {
        foreach ($mod in $inTools) { $lines += (Module-Lines $crateRel $mod $levels) }
        $inTools = @()
    }
    $blocks = [ordered]@{}
    foreach ($mod in $inTools) {
        # inside the inline module a `#[path]` is resolved relative to
        # src/tools/: one directory more
        $blocks['tools'] = @(@($blocks['tools'] | Where-Object { $_ }) + @(Module-Lines $crateRel $mod ($levels + 1)))
    }
    foreach ($mod in $siblings) {
        if (-not $mod.Contains('/')) { $lines += (Sibling-Lines $crateRel $mod $siblingRoot 1); continue }
        $dir = $mod.Split('/')[0]
        $blocks[$dir] = @(@($blocks[$dir] | Where-Object { $_ }) + @(Sibling-Lines $crateRel $mod $siblingRoot 2))
    }
    foreach ($dir in $blocks.Keys) {
        $name = $dir.Replace('-', '_')
        if ($RustKeywords -contains $name) { $name = 'r#' + $name }
        $lines += ('pub mod ' + $name + ' {')
        foreach ($line in $blocks[$dir]) { $lines += ('    ' + $line) }
        $lines += '}'
    }
    return $lines
}

function Save-Sibling-Snapshot([string]$crateRel, $mods, [string]$snapRoot) {
    # a snapshot ($SnapshotRef) of the sibling files of a unit (each file and
    # its module directory) under deps/local/ of the unit crate
    New-Item -ItemType Directory -Force -Path $snapRoot | Out-Null
    foreach ($mod in $mods) {
        $paths = @(& git -C $Root ls-tree -r --name-only $SnapshotRef -- "$crateRel/src/$mod.rs" "$crateRel/src/$mod")
        if ($paths.Count -eq 0) { throw "sibling $mod of $crateRel is not committed at $SnapshotRef" }
        $snapTar = Join-Path $snapRoot 'snapshot.tar'
        & git -C $Root archive --format=tar -o $snapTar $SnapshotRef @paths
        if ($LASTEXITCODE -ne 0) { throw "git archive $SnapshotRef failed for $mod" }
        & tar -xf $snapTar -C $snapRoot
        if ($LASTEXITCODE -ne 0) { throw "extracting the snapshot of $mod failed" }
        Remove-Item -LiteralPath $snapTar
    }
}

function Sibling-Lines([string]$crateRel, [string]$mod, [string]$snapRoot, [int]$depth) {
    # the #[path] attribute + declaration of a sibling file of the unit's
    # crate, compiled from its snapshot under deps/local/ of the unit crate;
    # $depth = how many directories above deps/ the #[path] is resolved from
    # (1: the root of the unit crate, 2: inside an inline module)
    $rel = "$crateRel/src/$mod.rs"
    if (-not (Test-Path -LiteralPath (Join-Path $snapRoot $rel))) {
        $rel = "$crateRel/src/$mod/mod.rs"
        if (-not (Test-Path -LiteralPath (Join-Path $snapRoot $rel))) { throw "sibling $mod of $crateRel is not in its snapshot" }
    }
    $name = $mod.Split('/')[-1].Replace('-', '_')
    if ($RustKeywords -contains $name) { $name = 'r#' + $name }
    return @(("#[path = `"$(('../' * $depth))deps/local/$rel`"]"), ('pub mod ' + $name + ';'))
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
    # sibling files of the unit's own crate it is built on (addon "built_on"):
    # a snapshot of them under deps/local/, like the shims
    $siblings = @()
    if ($info.ContainsKey('Siblings')) { $siblings = @($info.Siblings | Where-Object { $_ }) }
    $siblingRoot = Join-Path $unitDir 'deps/local'
    if ($siblings.Count -gt 0) {
        if (Test-Path -LiteralPath $siblingRoot) { Remove-Item -Recurse -Force -LiteralPath $siblingRoot }
        Save-Sibling-Snapshot $crateRel $siblings $siblingRoot
    }

    # ---- the shim packages ----------------------------------------------------
    $shimCounts = @{}
    foreach ($other in $shims.Keys) {
        $shimDir = Join-Path $unitDir "deps/$other"
        $shimSrc = Join-Path $shimDir 'src'
        New-Item -ItemType Directory -Force -Path $shimSrc | Out-Null
        $shimRel = "crates/core/$other"
        # A snapshot of the crate's sources at $SnapshotRef: the units porting the
        # crate are editing them right now, and a unit built on the crate must not
        # see a half-written file. The snapshot is refreshed by committing and
        # regenerating.
        $snapDir = Join-Path $shimDir 'snapshot'
        if (Test-Path -LiteralPath $snapDir) { Remove-Item -Recurse -Force -LiteralPath $snapDir }
        New-Item -ItemType Directory -Force -Path $snapDir | Out-Null
        $snapTar = Join-Path $shimDir 'snapshot.tar'
        & git -C $Root archive --format=tar -o $snapTar $SnapshotRef $shimRel/src
        if ($LASTEXITCODE -ne 0) { throw "git archive $SnapshotRef ${shimRel}/src failed" }
        & tar -xf $snapTar -C $snapDir
        if ($LASTEXITCODE -ne 0) { throw "extracting the snapshot of $other failed" }
        Remove-Item -LiteralPath $snapTar
        # A member of the unit's workspace (not a workspace of its own): one
        # target/ directory and one Cargo.lock for the unit and all its shims.
        $shimManifest = @(
            '# GENERATED by porting/scripts/make_unit_crates.ps1 - do not edit.',
            "# Shim for crate `"$other`": only the modules unit $unit is built on, compiled",
            "# from a snapshot ($SnapshotRef) of the crate, under the real crate name. Not committed.",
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
            "// Shim of crate $other for porting unit `"$unit`", built on the snapshot of",
            "// snapshot/$shimRel/src. Only the modules the unit is built on are declared.",
            ''
        )
        foreach ($mod in $shims[$other]) {
            # '*' is every module the crate's lib.rs declares (seen in the snapshot)
            $modList = @($mod)
            if ($mod -eq '*') { $modList = Lib-Modules (Join-Path $snapDir "$shimRel/src/lib.rs") }
            $shimCounts[$other] += $modList.Count
            foreach ($one in $modList) {
                # the module's file in the snapshot: src/<mod>.rs, or src/<mod>/mod.rs
                $modFile = "$shimRel/src/$one.rs"
                if (-not (Test-Path -LiteralPath (Join-Path $snapDir $modFile))) { $modFile = "$shimRel/src/$one/mod.rs" }
                $shimLib += "#[path = `"../snapshot/$modFile`"]"
                $shimLib += 'pub mod ' + $one.Replace('-', '_') + ';'
            }
        }
        # the crate's prelude, as its lib.rs defines it (the unit's code imports it)
        $inPrelude = $false
        foreach ($line in ((Get-Content -LiteralPath (Join-Path $snapDir "$shimRel/src/lib.rs")))) {
            if ($line -match '^pub mod prelude \{') { $inPrelude = $true }
            if ($inPrelude) {
                $shimLib += $line
                if ($line -eq '}') { $inPrelude = $false }
            }
        }
        Set-Content -LiteralPath (Join-Path $shimSrc 'lib.rs') -Value ($shimLib -join "`n") -Encoding ASCII
    }

    # ---- the unit crate -------------------------------------------------------
    $workspaceLines = @('[workspace]')
    if ($shims.Count -gt 0) {
        $quoted = @($shims.Keys | ForEach-Object { '"deps/' + $_ + '"' })
        $workspaceLines += 'members = [' + ($quoted -join ', ') + ']'
    }
    $packageLines = @(
        '[package]',
        "name = `"unit-$unit`"",
        'version = "0.0.0"',
        'edition = "2021"',
        'publish = false'
    )
    $devLines = @('[dev-dependencies]', ('tokio = ' + $WorkspaceDeps['tokio']))
    $whole = $info.ContainsKey('WholeCrate')
    if ($whole) {
        # a crate unit is the real crate itself, under its real name, compiled
        # from its real lib.rs, with the real crate's dev-dependencies
        $addonName = $unit.Substring(0, $unit.Length - '-integration'.Length)
        $libPath = (Join-Path $Root "$crateRel/src/lib.rs").Replace('\', '/')
        $packageLines = @(
            '[package]',
            "name = `"odoo_addon_$addonName`"",
            'version = "0.0.0"',
            'edition = "2021"',
            'publish = false',
            '',
            '[lib]',
            "path = `"$libPath`""
        )
        $devLines = @('[dev-dependencies]') + @(Read-CrateDevDependencies (Join-Path $Root "$crateRel/Cargo.toml"))
        if (@($devLines | Where-Object { $_ -match '^tokio\s*=' }).Count -eq 0) { $devLines += ('tokio = ' + $WorkspaceDeps['tokio']) }
    }
    $manifest = @(
        '# GENERATED by porting/scripts/make_unit_crates.ps1 - do not edit.',
        "# Scratch crate of porting unit `"$unit`": compiles only this unit's files of",
        "# $crateRel/src plus the crates it depends on. Its own workspace, so",
        '# that the real crate (still incomplete while units are ported in parallel) is',
        '# never built. Not committed.',
        ($workspaceLines -join "`n"),
        '',
        ($packageLines -join "`n"),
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
        ((Dependency-Lines $crateRel 4 $unit $skip $shims 'deps/') -join "`n"),
        '',
        ($devLines -join "`n"),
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
    if ($siblings.Count -gt 0) {
        $lib += '// Built on (other units of this crate, a snapshot of the committed files; read-only here): ' + ($siblings -join ', ')
    }
    $lib += '// Owned by this unit:'
    $kind = ''
    if ($info.ContainsKey('Kind')) { $kind = [string]$info.Kind }
    $lib += (Unit-Module-Lines $crateRel @($info.Modules) 5 $kind $siblings $siblingRoot)
    if ($localIncludes.Count -gt 0) {
        $lib += ''
        $lib += '// Built on (other units of this crate; read-only here):'
        foreach ($mod in $localIncludes) { $lib += (Module-Lines $crateRel $mod 5) }
    }
    if (-not $whole) {
        Set-Content -LiteralPath (Join-Path $srcDir 'lib.rs') -Value ($lib -join "`n") -Encoding ASCII
    }
    $shimNote = ''
    if ($shims.Count -gt 0) { $shimNote = ' + shims: ' + (($shims.Keys | ForEach-Object { "$_ ($($shimCounts[$_]))" }) -join ', ') }
    Write-Host "unit $unit -> $($unitDir.Substring($Root.Length + 1)) ($(@($info.Modules).Count) modules)$shimNote"
}
