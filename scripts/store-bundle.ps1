# Puts the packages for all processors into the one file that goes to Partner Center.
param([Parameter(Mandatory)] [string] $Dir)
$ErrorActionPreference = 'Stop'
$first = Get-ChildItem "$Dir/*.msix" | Select-Object -First 1
$version = $first.Name.Split('_')[1]
$makeappx = (Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" | Sort-Object FullName)[-1].FullName
& $makeappx bundle /d $Dir /p "$Dir/Roy_$version.msixbundle" /bv $version /o
if ($LASTEXITCODE) { throw 'makeappx failed' }
