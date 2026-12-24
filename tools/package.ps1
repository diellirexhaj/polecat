# Puts the finished program, the sketch, the guides and all licences into dist/polecat-NAME.zip.
param([string]$Target = "", [string]$Name = "windows-x64")
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$built = if ($Target) { "$root/target/$Target/release" } else { "$root/target/release" }
$exe = @("$built/polecat.exe", "$built/polecat") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $exe) { throw "Build first: cargo build --release -p polecat" }
$folder = "$root/dist/polecat-$Name"
if (Test-Path $folder) { Remove-Item $folder -Recurse -Force }
New-Item -ItemType Directory -Force "$folder/licences" | Out-Null
Copy-Item $exe $folder
Copy-Item "$root/firmware" "$folder/firmware" -Recurse
Copy-Item "$root/README.md", "$root/LICENSE" $folder
New-Item -ItemType Directory -Force "$folder/docs" | Out-Null
Copy-Item "$root/docs/*" "$folder/docs" -Recurse
New-Item -ItemType Directory -Force "$folder/web" | Out-Null
Copy-Item "$root/web/icon.svg" "$folder/web"
Copy-Item "$root/crates/app/assets/*.txt", "$root/THIRD-PARTY.md" "$folder/licences"
$zip = "$root/dist/polecat-$Name.zip"
if (Test-Path $zip) { Remove-Item $zip }
if ($IsLinux -or $IsMacOS) {
    # Compress-Archive forgets that the program may be run.
    Push-Location "$root/dist"; zip -qr $zip "polecat-$Name"; Pop-Location
} else {
    Compress-Archive $folder $zip
}
Get-Item $zip | Select-Object Name, Length
