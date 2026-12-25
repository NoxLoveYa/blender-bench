# Makes the download of a release, target\package\blender-bench-<version>-windows-x64.zip: the programs, the committed
# cases, versions, docs and skill, and the licences. Prints its path.
# Needs: cargo install cargo-about --locked --version 0.9.3 --features cli
$root = Split-Path $PSScriptRoot
function Test-Exit($what) { if ($LASTEXITCODE -ne 0) { throw "$what failed with exit code $LASTEXITCODE" } }
Push-Location $root
$flags = $env:CARGO_ENCODED_RUSTFLAGS
try {
    if (git status --porcelain) { throw 'commit first: the download holds what is committed' }
    $target = Join-Path $root 'target\package'
    # No folder of this PC in the programs, and no Visual C++ runtime to install.
    $cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$HOME\.cargo" }
    $env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$cargo=cargo", "--remap-path-prefix=$root=blender-bench",
        '-Ctarget-feature=+crt-static' -join [char]0x1f
    cargo build --release --locked --workspace --target-dir $target
    Test-Exit 'cargo build'

    $meta = cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
    Test-Exit 'cargo metadata'
    $version = ($meta.packages | Where-Object name -eq 'bbench').version
    $name = "blender-bench-$version-windows-x64"
    $folder = Join-Path $target $name
    if (Test-Path $folder) { Remove-Item $folder -Recurse -Force }
    git archive --format=zip -o "$target\source.zip" HEAD cases versions blender docs skill README.md CHANGELOG.md LICENSE
    Test-Exit 'git archive'
    Expand-Archive "$target\source.zip" $folder -ErrorAction Stop
    Copy-Item "$target\release\bbench.exe", "$target\release\blender-bench.exe" $folder -ErrorAction Stop

    $notices = Join-Path $folder 'THIRD-PARTY.md'
    cargo about generate --locked --fail --workspace -c about.toml -o $notices about.hbs
    Test-Exit 'cargo about'
    # cargo-about finds no text for the licence of Slint that we take, nor the font's.
    $of = { param($crate) Split-Path ($meta.packages | Where-Object name -eq $crate).manifest_path }
    $text = [IO.File]::ReadAllText($notices)
    foreach ($part in @(
            @('Slint', "$(& $of 'slint')\LICENSES\LicenseRef-Slint-Royalty-free-2.0.md"),
            @('Hanken Grotesk', "$(& $of 'nuk')\ui\fonts\OFL.txt"))) {
        $text += "## $($part[0])`n`n``````text`n$([IO.File]::ReadAllText($part[1]).TrimEnd())`n```````n`n"
    }
    [IO.File]::WriteAllText($notices, $text)

    Compress-Archive $folder "$folder.zip" -Force -ErrorAction Stop
    Write-Output "$folder.zip"
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $flags
    Pop-Location
}
