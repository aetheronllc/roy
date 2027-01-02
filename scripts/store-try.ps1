# Installs a package signed with a certificate made on the spot, and starts it the way the Start
# menu does. For GitHub's machines: it makes this computer trust the certificate.
param([Parameter(Mandatory)] [string] $Package)
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'not on your own computer' }

Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead((Resolve-Path $Package))
$reader = [IO.StreamReader]::new($zip.GetEntry('AppxManifest.xml').Open())
$m = [xml]$reader.ReadToEnd()
$reader.Close(); $zip.Dispose()
$id = $m.Package.Identity

$cert = New-SelfSignedCertificate -Type Custom -Subject $id.Publisher -KeyUsage DigitalSignature `
  -CertStoreLocation Cert:\CurrentUser\My -FriendlyName 'Roy test' `
  -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
$pfx = "$env:RUNNER_TEMP/roy-test.pfx"
$pass = ConvertTo-SecureString ([guid]::NewGuid()) -AsPlainText -Force
Export-PfxCertificate $cert -FilePath $pfx -Password $pass | Out-Null
Import-PfxCertificate $pfx -CertStoreLocation Cert:\LocalMachine\TrustedPeople -Password $pass | Out-Null

$arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' }
$signtool = (Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\$arch\signtool.exe" | Sort-Object FullName)[-1].FullName
$signed = "$env:RUNNER_TEMP/$(Split-Path $Package -Leaf)"
Copy-Item $Package $signed -Force
& $signtool sign /fd SHA256 /sha1 $cert.Thumbprint $signed
if ($LASTEXITCODE) { throw 'signtool failed' }

Get-AppxPackage $id.Name | Remove-AppxPackage
Add-AppxPackage $signed
$p = Get-AppxPackage $id.Name
if (-not $p) { throw 'not installed' }
Write-Host "installed $($p.PackageFullName)"

Start-Process "shell:AppsFolder\$($p.PackageFamilyName)!Roy"
foreach ($i in 1..60) {
  Start-Sleep 1
  $r = Get-Process roy -ErrorAction Ignore | Where-Object MainWindowTitle -eq 'Roy'
  if ($r) { break }
}
if (-not $r) { throw 'no window' }
if ($r.Path -notlike '*WindowsApps*') { throw "started from $($r.Path)" }
Write-Host "window shown, from $($r.Path)"
