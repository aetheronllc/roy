# Packs roy.exe for the Microsoft Store.
#
#   scripts/store-package.ps1 -Exe src-tauri/target/release/roy.exe -Arch x64 -Out store-out
#
# The identity comes from Partner Center (Product management, Product identity) through the
# environment: STORE_NAME, STORE_PUBLISHER, STORE_PUBLISHER_DISPLAY, STORE_DISPLAY. Without them
# the package is good for trying out, and the Store would refuse it.
param(
  [Parameter(Mandatory)] [string] $Exe,
  [Parameter(Mandatory)] [ValidateSet('x64', 'arm64')] [string] $Arch,
  [Parameter(Mandatory)] [string] $Out
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot

function Given($name, $else) {
  $v = [Environment]::GetEnvironmentVariable($name)
  if ($v) { [Security.SecurityElement]::Escape($v) } else { $else }
}
function Tool($name) {
  $host_arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' }
  $found = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\$host_arch\$name" | Sort-Object FullName
  if (-not $found) { throw "$name is not here, install the Windows SDK" }
  $found[-1].FullName
}
function Run($tool) {
  & $tool @args | Out-Host
  if ($LASTEXITCODE) { throw "$tool failed" }
}

# The Store wants four numbers, the first not 0 and the last 0. So 0.4.0 becomes 1.4.0.0.
$v = (Get-Content "$root/src-tauri/tauri.conf.json" -Raw | ConvertFrom-Json).version -split '\.'
$version = "$([int]$v[0] + 1).$($v[1]).$($v[2]).0"

$dir = Join-Path ([IO.Path]::GetTempPath()) "roy-store-$Arch"
Remove-Item $dir -Recurse -Force -ErrorAction Ignore
New-Item "$dir/Assets" -ItemType Directory -Force | Out-Null
New-Item $Out -ItemType Directory -Force | Out-Null
Copy-Item $Exe "$dir/roy.exe"
Copy-Item "$root/store/assets/*" "$dir/Assets"
Copy-Item "$root/LICENSE" $dir

$m = Get-Content "$root/store/AppxManifest.xml" -Raw -Encoding utf8
$m = $m.Replace('@NAME@', (Given STORE_NAME 'AETHERON.Roy'))
$m = $m.Replace('@PUBLISHER@', (Given STORE_PUBLISHER 'CN=Roy test'))
$m = $m.Replace('@PUBLISHER_DISPLAY@', (Given STORE_PUBLISHER_DISPLAY 'AETHERON'))
$m = $m.Replace('@DISPLAY@', (Given STORE_DISPLAY 'Roy'))
$m = $m.Replace('@VERSION@', $version).Replace('@ARCH@', $Arch)
[IO.File]::WriteAllText("$dir/AppxManifest.xml", $m)

# An index of the pictures, by size and theme.
$makepri = Tool makepri.exe
Run $makepri createconfig /cf "$dir/../priconfig-$Arch.xml" /dq en-us /o
Run $makepri new /pr $dir /cf "$dir/../priconfig-$Arch.xml" /mn "$dir/AppxManifest.xml" /of "$dir/resources.pri" /o

$file = Join-Path $Out "Roy_${version}_$Arch.msix"
Run (Tool makeappx.exe) pack /d $dir /p $file /o
Write-Output $file
