<#
.SYNOPSIS
Builds dist\Pond-VERSION-windows-x64.zip, which holds Pond.exe and nothing else.

.DESCRIPTION
Pond.exe isn't signed, so Windows asks before it runs one from another computer for the first time.
#>
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
Push-Location $root
try {
    $target = 'x86_64-pc-windows-msvc'
    # The C runtime goes into the program, so that it runs without Microsoft's redistributable.
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
    cargo build --release --locked --target $target -p pond-app
    if ($LASTEXITCODE -ne 0) { throw "cargo failed with exit code $LASTEXITCODE" }

    $metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
    $version = ($metadata.packages | Where-Object name -eq 'pond-app').version
    $built = Join-Path $metadata.target_directory "$target\release\pond.exe"
    $dist = Join-Path $root 'dist'
    New-Item -ItemType Directory -Force $dist | Out-Null
    $exe = Join-Path $dist 'Pond.exe'
    Copy-Item -Force $built $exe

    $info = (Get-Item $exe).VersionInfo
    if ($info.ProductName -ne 'Pond' -or $info.ProductVersion -ne $version) {
        throw "Pond.exe says it is '$($info.ProductName)' '$($info.ProductVersion)'"
    }
    $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($exe))
    if ($text -match '(?i)(vcruntime|msvcp)\d+[_\d]*\.dll') {
        throw "Pond.exe needs Microsoft's C runtime installed"
    }
    $zip = Join-Path $dist "Pond-$version-windows-x64.zip"
    Compress-Archive -Force -Path $exe -DestinationPath $zip
    Write-Host "$zip, $([math]::Round((Get-Item $zip).Length / 1MB, 1)) MB"
} finally {
    Pop-Location
}
