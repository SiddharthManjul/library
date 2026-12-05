# Runs the desktop app on Windows against a Library dev server (run `just serve` in WSL; WSL forwards
# localhost to Windows). Dev only. Usage: powershell -ExecutionPolicy Bypass -File scripts\dev-app.ps1
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
cargo build -p library-node
if ($LASTEXITCODE -ne 0) { throw 'library-node did not build' }
$dev = Join-Path (Get-Location) '.dev'
New-Item -ItemType Directory -Force $dev | Out-Null
if (-not $env:LIBRARY_GATEWAY_URL) { $env:LIBRARY_GATEWAY_URL = 'http://127.0.0.1:8080' }
# The debug node may sync to a disk Windows does not report as encrypted (see ADR 0015).
$env:LIBRARY_DEV_ALLOW_UNENCRYPTED_DISK = '1'
if (-not $env:LIBRARY_DATA_DIR) { $env:LIBRARY_DATA_DIR = Join-Path $dev 'node-data' }
if (-not $env:LIBRARY_DEV_KEYCHAIN_FILE) { $env:LIBRARY_DEV_KEYCHAIN_FILE = Join-Path $dev 'keychain.json' }
if (-not $env:LIBRARY_ASK_MODEL) { $env:LIBRARY_ASK_MODEL = 'kiro:claude-haiku-5.5' }
Set-Location apps\desktop
if (-not (Test-Path node_modules)) { pnpm install }
pnpm dev
