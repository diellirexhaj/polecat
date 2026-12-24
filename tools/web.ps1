# Builds the browser version into target/site.
# Needs: rustup target add wasm32-unknown-unknown, and wasm-bindgen in the version named in Cargo.lock.
param([string]$Bindgen = "wasm-bindgen", [int]$Jobs = 3)
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
try {
    cargo build --locked -p polecat --profile web --target wasm32-unknown-unknown --jobs $Jobs
    if ($LASTEXITCODE -ne 0) { throw "cargo failed" }
    & $Bindgen target/wasm32-unknown-unknown/web/polecat.wasm --target web --no-typescript --out-dir target/site --out-name polecat
    if ($LASTEXITCODE -ne 0) { throw "wasm-bindgen failed" }
    Copy-Item web/* target/site -Recurse -Force
    Get-ChildItem target/site | Select-Object Name, Length | Format-Table | Out-String | Write-Output
} finally { Pop-Location }
