# Builds a Rapture Foxtrot release:
#   releases\RaptureFoxtrot-Setup.exe   the installer (Inno Setup 6, per user or for all users)
# The version comes from Cargo.toml ([workspace.package]).
# Needs: Rust (stable, MSVC) and Inno Setup 6. The same script runs in the GitHub workflow
# (.github/workflows/release.yml) when a release is published there.
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
Set-Location $root
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { $env:Path += ";$env:USERPROFILE\.cargo\bin" }

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$iscc = @((Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source,
          "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") |
        Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 is not installed (https://jrsoftware.org/isdl.php).' }

# Versions are major.minor (1.0, 1.1, 2.0); Cargo needs a third number, always 0.
if ($version -notmatch '^\d+\.\d+\.0$') { throw "Version $version must be major.minor.0 (shown as major.minor)." }
$short = $version -replace '\.0$', ''
Write-Host "Rapture Foxtrot $short" -ForegroundColor Cyan
$ErrorActionPreference = 'Continue'
cargo build --release --locked -p foxtrot-daemon -p foxtrot-cli -p foxtrot-gui
$ok = $LASTEXITCODE -eq 0
$ErrorActionPreference = 'Stop'
if (-not $ok) { throw 'The build failed.' }

$out = Join-Path $root 'releases'
New-Item -ItemType Directory -Force $out | Out-Null
& $iscc /Q "/DAppVersion=$short" "/DSourceDir=$root\target\release" "/DOutputDir=$out" (Join-Path $root 'installer\RaptureFoxtrot.iss')
if ($LASTEXITCODE) { throw 'The installer could not be made.' }
Get-Item (Join-Path $out "RaptureFoxtrot-Setup.exe") | ForEach-Object { Write-Host ("  {0}  {1:N1} MB" -f $_.FullName, ($_.Length / 1MB)) }
