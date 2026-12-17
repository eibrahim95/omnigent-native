$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/../.."

if ((rustc -vV) -notcontains 'host: x86_64-pc-windows-msvc') {
    throw 'Expected an x64 Windows MSVC toolchain'
}
cargo build --release --locked
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$version = (cargo pkgid) -replace '.*[#@]', ''
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$name = "omnigent-native-$version"
$archive = "dist/$name-windows-x86_64.zip"
$stage = [System.IO.Directory]::CreateTempSubdirectory()
try {
    $folder = Join-Path $stage.FullName $name
    New-Item -ItemType Directory -Force $folder, dist | Out-Null
    Copy-Item target/release/omnigent_native.exe, LICENSE, THIRD_PARTY_NOTICES.md, packaging/linux/LICENSE-* $folder
    Copy-Item assets/fonts/adwaita-sans/LICENSE "$folder/LICENSE-ADWAITA-SANS"
    $out = (& "$folder/omnigent_native.exe" --version | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or $out -ne "omnigent_native $version") {
        throw "Unexpected --version: $out"
    }
    Compress-Archive -Path $folder -DestinationPath $archive -Force
    Write-Output $archive
} finally {
    Remove-Item -LiteralPath $stage.FullName -Recurse -Force
}
