param([Parameter(ValueFromRemainingArguments = $true)][string[]]$CargoArgs)
$ErrorActionPreference = 'Stop'
$ws = Split-Path -Parent $PSScriptRoot
if (-not $CargoArgs) { $CargoArgs = @('--version') }
docker run --rm `
  --network opref_backend `
  -v "${ws}:/work" `
  -v "oprs-cargo:/usr/local/cargo" `
  -v "oprs-target:/work/target" `
  -w /work `
  oprs-builder:1.90 cargo @CargoArgs
exit $LASTEXITCODE
