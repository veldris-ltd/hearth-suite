# Windows end-to-end run for the Hearth Suite test client (P12.3, AC-WIN-2,
# AC-WIN-5, AC-WIN-6). For a throwaway Windows machine (CI runner or test VM):
# it installs software, changes firewall and audit policy, and deletes this
# user's Hearth Suite data. Run from an elevated PowerShell 7 at the repository
# root, with Node.js 22 and tauri-driver on PATH.
#
#   1. Install the MSI silently (msiexec /qn).
#   2. Block the app's and WebView2's traffic to the internet (loopback stays
#      open for the WebDriver link) and audit Windows Filtering Platform
#      connections, so any attempt is recorded with its process.
#   3. Run apps/e2e/windows/journeys.test.mjs against the installed binary
#      through tauri-driver and a matching msedgedriver.
#   4. Zero egress (journey f): no internet connection attempt, allowed or
#      blocked, by the app or its WebView2 processes during the run.
#   5. Uninstall (msiexec /x) and check %APPDATA%\Hearth for key material in the
#      clear (journey e, AC-WIN-6). Until P13.1 the plaintext identity.seed is a
#      known failure: it is reported, and fails the run only with
#      -RequireNoPlaintextSeed (P13.1 turns that on).
#
# Writes summary.json and summary.md to -Out, next to the journey screenshots.
#
# Usage: pwsh -File apps/e2e/windows/run-windows.ps1 -Msi <path> -Out <dir> [-RequireNoPlaintextSeed]
param(
  [Parameter(Mandatory = $true)] [string] $Msi,
  [Parameter(Mandatory = $true)] [string] $Out,
  [switch] $RequireNoPlaintextSeed
)

$ErrorActionPreference = "Stop"
$Msi = (Resolve-Path $Msi).Path
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$results = [ordered]@{}
$failed = $false

function Write-Step([string] $text) { Write-Host "==> $text" }

# Windows Filtering Platform "Filtering Platform Connection" audit subcategory,
# by GUID so it works on any display language.
$WfpConnection = "{0CCE9226-69AE-11D9-BED3-505054503030}"
$ruleGroup = "Hearth Suite e2e"

# ---- 1. Install ---------------------------------------------------------------
Write-Step "Installing $Msi"
$installLog = Join-Path $Out "install.log"
$p = Start-Process msiexec.exe -ArgumentList @("/i", "`"$Msi`"", "/qn", "/l*v", "`"$installLog`"") -Wait -PassThru
if ($p.ExitCode -ne 0) { throw "msiexec install failed with exit code $($p.ExitCode); see $installLog" }
$installDir = Join-Path $env:ProgramFiles "Hearth Suite"
$app = Get-ChildItem -Path $installDir -Filter *.exe |
  Where-Object { $_.Name -notmatch "unins" } | Select-Object -First 1
if (-not $app) { throw "no application executable found in $installDir" }
Write-Step "Installed: $($app.FullName)"
$results.install = "PASS"

# ---- 2. Firewall and audit ------------------------------------------------------
$webview = Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft\EdgeWebView\Application" -Recurse -Filter msedgewebview2.exe -ErrorAction SilentlyContinue |
  Sort-Object FullName -Descending | Select-Object -First 1
$watched = @($app.FullName) + @($webview | ForEach-Object FullName)
foreach ($program in $watched) {
  New-NetFirewallRule -DisplayName "$ruleGroup block $(Split-Path $program -Leaf)" -Group $ruleGroup `
    -Direction Outbound -Program $program -RemoteAddress Internet -Action Block | Out-Null
}
auditpol /set /subcategory:$WfpConnection /success:enable /failure:enable | Out-Null
$auditStart = Get-Date

# ---- 3. Journeys ----------------------------------------------------------------
$wv2Version = (Get-ItemProperty "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" -ErrorAction SilentlyContinue).pv
if (-not $wv2Version) { throw "WebView2 runtime version not found" }
Write-Step "WebView2 $wv2Version; fetching the matching msedgedriver"
$driverDir = Join-Path ($env:RUNNER_TEMP ?? $env:TEMP) "msedgedriver-$wv2Version"
if (-not (Test-Path (Join-Path $driverDir "msedgedriver.exe"))) {
  $zip = Join-Path ($env:RUNNER_TEMP ?? $env:TEMP) "edgedriver-$wv2Version.zip"
  Invoke-WebRequest "https://msedgedriver.microsoft.com/$wv2Version/edgedriver_win64.zip" -OutFile $zip
  Expand-Archive $zip -DestinationPath $driverDir -Force
}
$edgeDriver = Join-Path $driverDir "msedgedriver.exe"

$driverLog = Join-Path $Out "tauri-driver.log"
$driver = Start-Process tauri-driver -ArgumentList @("--port", "4444", "--native-driver", "`"$edgeDriver`"") `
  -RedirectStandardError $driverLog -PassThru -WindowStyle Hidden
Start-Sleep -Seconds 3
try {
  $env:HEARTH_APP = $app.FullName
  $env:HEARTH_E2E_FRESH = "1"
  $env:HEARTH_E2E_OUT = $Out
  node --test --test-reporter=spec --test-reporter-destination=stdout `
    --test-reporter=tap --test-reporter-destination="$(Join-Path $Out 'journeys.tap')" `
    apps/e2e/windows/journeys.test.mjs
  $results.journeys = if ($LASTEXITCODE -eq 0) { "PASS" } else { "FAIL" }
  if ($LASTEXITCODE -ne 0) { $failed = $true }
}
finally {
  Stop-Process -Id $driver.Id -Force -ErrorAction SilentlyContinue
  Get-Process msedgedriver -ErrorAction SilentlyContinue | Stop-Process -Force
}

# ---- 4. Zero egress (journey f) ---------------------------------------------------
Write-Step "Checking for internet connection attempts since $auditStart"
$names = $watched | ForEach-Object { (Split-Path $_ -Leaf).ToLowerInvariant() }
$attempts = Get-WinEvent -FilterHashtable @{ LogName = "Security"; Id = 5156, 5157; StartTime = $auditStart } -ErrorAction SilentlyContinue |
  ForEach-Object {
    $x = [xml]$_.ToXml()
    $data = @{}
    foreach ($d in $x.Event.EventData.Data) { $data[$d.Name] = $d.'#text' }
    [pscustomobject]@{
      Time        = $_.TimeCreated
      Event       = $_.Id
      Application = $data.Application
      Destination = $data.DestAddress
      Port        = $data.DestPort
      Direction   = $data.Direction
    }
  } |
  Where-Object {
    $leaf = [IO.Path]::GetFileName($_.Application).ToLowerInvariant()
    ($names -contains $leaf) -and
    ($_.Destination -notmatch '^(127\.|::1$|0\.0\.0\.0$|::$)') -and
    ($_.Direction -match '14593|Outbound')
  }
$attempts | ConvertTo-Json -Depth 3 | Set-Content (Join-Path $Out "egress-attempts.json")
if (@($attempts).Count -eq 0) {
  $results.zero_egress = "PASS"
} else {
  $results.zero_egress = "FAIL: $(@($attempts).Count) internet connection attempt(s); see egress-attempts.json"
  $failed = $true
}

# ---- 5. Uninstall and leftovers (journey e, AC-WIN-6) --------------------------------
Write-Step "Uninstalling"
$uninstallLog = Join-Path $Out "uninstall.log"
$p = Start-Process msiexec.exe -ArgumentList @("/x", "`"$Msi`"", "/qn", "/l*v", "`"$uninstallLog`"") -Wait -PassThru
$results.uninstall = if ($p.ExitCode -eq 0 -and -not (Test-Path $app.FullName)) { "PASS" } else { "FAIL: exit $($p.ExitCode)" }
if ($results.uninstall -ne "PASS") { $failed = $true }

$dataDir = Join-Path $env:APPDATA "Hearth"
$seed = Join-Path $dataDir "identity.seed"
# A raw 32-byte file in the data directory is the shape of a seed in the clear.
$suspect = @(Get-ChildItem $dataDir -File -Recurse -ErrorAction SilentlyContinue |
  Where-Object { $_.Name -eq "identity.seed" -or $_.Length -eq 32 })
if ($suspect.Count -eq 0) {
  $results.no_plaintext_seed = "PASS"
} elseif ($RequireNoPlaintextSeed) {
  $results.no_plaintext_seed = "FAIL: $($suspect.FullName -join ', ')"
  $failed = $true
} else {
  $results.no_plaintext_seed = "KNOWN FAILURE (until P13.1, AC-WIN-6): $($suspect.FullName -join ', ')"
}

# ---- Clean up and report ---------------------------------------------------------------
Get-NetFirewallRule -Group $ruleGroup -ErrorAction SilentlyContinue | Remove-NetFirewallRule
$results.webview2 = $wv2Version
$results.result = if ($failed) { "FAIL" } else { "PASS" }
$results | ConvertTo-Json | Set-Content (Join-Path $Out "summary.json")
$lines = @("# Windows e2e summary", "", "| Check | Result |", "|---|---|")
foreach ($k in $results.Keys) { $lines += "| $k | $($results[$k]) |" }
$lines | Set-Content (Join-Path $Out "summary.md")
if ($env:GITHUB_STEP_SUMMARY) { $lines | Add-Content $env:GITHUB_STEP_SUMMARY }
$lines | ForEach-Object { Write-Host $_ }
if ($failed) { exit 1 }
