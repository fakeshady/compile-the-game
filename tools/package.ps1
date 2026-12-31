# Builds the zip and the installer in dist. The game is one exe that needs nothing installed.
# The installer needs Inno Setup 6. Without it, only the zip is made.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)

# The C runtime goes inside the exe. A separate target folder keeps normal builds warm.
# File paths inside it would otherwise give away the builder's user name.
# The separator lets paths contain spaces.
$flags = '-C', 'target-feature=+crt-static', "--remap-path-prefix=$env:USERPROFILE=home", "--remap-path-prefix=$PWD=game"
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
cargo build --release --locked -p ce-game --features package --target-dir target\package
if ($LASTEXITCODE -ne 0) { throw 'The build failed.' }
$env:CARGO_ENCODED_RUSTFLAGS = $null
$bytes = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$PWD\target\package\release\ce-game.exe"))
if ($bytes.Contains($env:USERPROFILE)) { throw 'The exe contains your user folder. Not packaging it.' }
if (-not (Get-Item target\package\release\ce-game.exe).VersionInfo.ProductName) {
    throw 'The exe has no icon or version details. Is the Windows SDK installed?'
}

$name = 'compile-error-inheritance'
$out = "target\package\$name"
if (Test-Path $out) { Remove-Item $out -Recurse -Force }
New-Item -ItemType Directory -Force $out, dist | Out-Null
Copy-Item target\package\release\ce-game.exe "$out\Compile Error Inheritance.exe"
Copy-Item tools\README.txt $out

$notices = New-Object System.Text.StringBuilder
[void]$notices.AppendLine("This game includes the following open source libraries.`r`nTheir source code is at the addresses shown.")
$meta = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
foreach ($p in $meta.packages | Where-Object { $_.source } | Sort-Object name) {
    [void]$notices.AppendLine("`r`n==== $($p.name) $($p.version) - $($p.license)`r`nhttps://crates.io/crates/$($p.name)/$($p.version)`r`n")
    Get-ChildItem (Split-Path $p.manifest_path) -File |
        Where-Object { $_.Name -match '^(LICEN|COPYING|UNLICENSE|NOTICE)' } |
        ForEach-Object { [void]$notices.AppendLine([IO.File]::ReadAllText($_.FullName)) }
}
[IO.File]::WriteAllText("$PWD\$out\THIRD-PARTY.txt", $notices.ToString())

Compress-Archive $out "dist\$name-windows.zip" -Force
$made = @("dist\$name-windows.zip")

$iscc = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if ($iscc) {
    $version = ($meta.packages | Where-Object { $_.name -eq 'ce-game' }).version
    & $iscc /Qp "/DAppVersion=$version" "/DSource=$PWD\$out" tools\installer.iss
    if ($LASTEXITCODE -ne 0) { throw 'The installer could not be built.' }
    $made += 'dist\Compile-Error-Inheritance-Setup.exe'
} else {
    Write-Warning 'Inno Setup 6 was not found, so only the zip was made.'
}
$made | ForEach-Object { Get-FileHash $_ -Algorithm SHA256 } | Format-List Path, Hash
