# Verify the Authenticode signatures of the Windows installers (AC-DESK-4, AC-WIN-3).
#
# Every .msi and .exe directly in -Dist must pass signtool's full policy, report Status Valid,
# carry a timestamp and be signed by the expected publisher. With -Unpack, so must the
# hearth-desktop.exe inside each of them.
#
#   windows-verify.ps1 -Dist dist -Unpack                       signed by Veldris Ltd
#   windows-verify.ps1 -Dist dist -Unpack -Thumbprint <sha1>    signed by this certificate
param(
  [Parameter(Mandatory = $true)] [string] $Dist,
  [string] $Organisation = "Veldris (Ltd\.?|Limited)",
  [string] $Thumbprint = "",
  [switch] $Unpack
)
$ErrorActionPreference = "Stop"

$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter signtool.exe |
  Where-Object { $_.FullName -match "\\x64\\" } | Sort-Object FullName -Descending | Select-Object -First 1
if (-not $signtool) { throw "signtool.exe not found; install the Windows SDK" }

function Assert-Signed([string] $Path, [string] $Name) {
  & $signtool.FullName verify /pa /all $Path | Out-Host
  if ($LASTEXITCODE -ne 0) { throw "$Name does not verify" }
  $signature = Get-AuthenticodeSignature $Path
  if ($signature.Status -ne "Valid") { throw "$Name has signature status $($signature.Status)" }
  if (-not $signature.TimeStamperCertificate) { throw "$Name has no timestamp" }
  $signer = $signature.SignerCertificate
  if ($Thumbprint) {
    if ($signer.Thumbprint -ne $Thumbprint) { throw "$Name is signed by another certificate: $($signer.Subject)" }
  }
  elseif ($signer.Subject -notmatch "(^|, )O=`"?($Organisation)`"?(,|$)") {
    throw "$Name is signed by another publisher: $($signer.Subject)"
  }
  Write-Host "signed: $Name by $($signer.Subject)"
}

$installers = @(Get-ChildItem $Dist -File | Where-Object { $_.Extension -in ".msi", ".exe" })
if ($installers.Count -eq 0) { throw "no installers in $Dist" }
foreach ($installer in $installers) {
  Assert-Signed $installer.FullName $installer.Name
  if (-not $Unpack) { continue }
  $out = Join-Path ([IO.Path]::GetTempPath()) ("hearth-verify-" + [Guid]::NewGuid())
  New-Item -ItemType Directory $out | Out-Null
  try {
    if ($installer.Extension -eq ".msi") {
      # An administrative install only unpacks the files.
      $msi = Start-Process msiexec -Wait -PassThru -ArgumentList "/a `"$($installer.FullName)`" /qn TARGETDIR=`"$out`""
      if ($msi.ExitCode -ne 0) { throw "msiexec /a failed with exit code $($msi.ExitCode)" }
    }
    else {
      & 7z x -y "-o$out" $installer.FullName | Out-Null
      if ($LASTEXITCODE -ne 0) { throw "7z could not unpack $($installer.Name)" }
    }
    $apps = @(Get-ChildItem $out -Recurse -Filter "hearth-desktop.exe")
    if ($apps.Count -ne 1) { throw "expected one hearth-desktop.exe in $($installer.Name), found $($apps.Count)" }
    Assert-Signed $apps[0].FullName "$($installer.Name) > hearth-desktop.exe"
  }
  finally {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $out
  }
}
