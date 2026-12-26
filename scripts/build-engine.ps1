# Windows version of build-engine.sh. Requires git and the .NET 10 SDK.
param([string]$Work, [string]$Out)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $Work) { $Work = Join-Path $root 'engine/.work' }
if (-not $Out) { $Out = Join-Path $root 'engine/dist' }
$commit = (Get-Content (Join-Path $root 'engine/LIBPROSPEROPKG_COMMIT')).Trim()
$lib = Join-Path $Work 'vendor/LibProsperoPKG'
New-Item -ItemType Directory -Force $Work | Out-Null
foreach ($f in 'Program.cs', 'ps5pkg-engine.csproj', 'NuGet.config', 'Sha3Fallback.cs', 'Directory.Build.targets') { Copy-Item (Join-Path $root "engine/$f") $Work -Force }
if (-not (Test-Path (Join-Path $lib '.git'))) { git clone --quiet https://github.com/SvenGDK/LibProsperoPKG.git $lib }
git -C $lib checkout --quiet --force $commit
if ((git -C $lib rev-parse HEAD) -ne $commit) { throw "could not check out $commit" }
dotnet publish (Join-Path $Work 'ps5pkg-engine.csproj') -c Release -o $Out -p:LibProsperoPkgCommit=$commit --nologo
if ($LASTEXITCODE -ne 0) { throw 'build failed' }
Copy-Item (Join-Path $lib 'LICENSE') (Join-Path $Out 'LICENSE-GPL-3.0.txt') -Force
Write-Host "Engine built: $Out/ps5pkg-engine.dll"
