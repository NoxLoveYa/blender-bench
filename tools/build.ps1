# Builds the workspace in release and puts bbench.exe and blender-bench.exe into one folder, so that agents have one
# path that stays and never need cargo. Works while a window or a benchmark runs from there. They keep using the cases
# and results of this checkout.
param([string]$To = 'E:\tools\blender-bench')
$root = Split-Path $PSScriptRoot
cargo build --release --workspace --manifest-path "$root\Cargo.toml"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$metadata = cargo metadata --no-deps --format-version 1 --manifest-path "$root\Cargo.toml"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$built = Join-Path ($metadata | ConvertFrom-Json).target_directory 'release'

$ErrorActionPreference = 'Stop'
$bin = (New-Item -ItemType Directory -Force $To).FullName
foreach ($name in 'bbench.exe', 'blender-bench.exe') {
    $exe = Join-Path $bin $name
    Copy-Item -LiteralPath (Join-Path $built $name) "$exe.new" -Force
    # A program that runs cannot be overwritten or removed, but it can be renamed.
    if (Test-Path -LiteralPath $exe) { Move-Item -LiteralPath $exe "$exe.old-$([DateTime]::Now.Ticks)" }
    Move-Item -LiteralPath "$exe.new" $exe
}
# Only what this script renamed, never another file in the folder. Those that still run stay until a later build.
Get-ChildItem -LiteralPath $bin -File |
    Where-Object Name -match '^(bbench|blender-bench)\.exe\.old-\d+$' |
    ForEach-Object { Remove-Item -LiteralPath $_.FullName -ErrorAction SilentlyContinue }
Write-Host "Built $bin\bbench.exe and $bin\blender-bench.exe"
