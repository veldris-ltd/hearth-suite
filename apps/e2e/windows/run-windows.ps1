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
#      clear (journey e, AC-WIN-6). Since P13.1 the seed is wrapped under a key in
#      Windows Credential Manager and only identity.sealed (ciphertext) may
#      remain, so a plaintext identity.seed or any raw 32-byte file fails the run.
#
# Writes summary.json and summary.md to -Out, next to the journey screenshots.
#
# Usage: pwsh -File apps/e2e/windows/run-windows.ps1 -Msi <path> -Out <dir>
param(
  [Parameter(Mandatory = $true)] [string] $Msi,
  [Parameter(Mandatory = $true)] [string] $Out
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
# The DNS client log names the hosts behind any attempt (matched by process ID below).
wevtutil sl Microsoft-Windows-DNS-Client/Operational /e:true | Out-Null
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

# ---- 3a. Diagnostics: launch the app directly, without the driver ------------------------
# msedgedriver hands WebView2 its debugging port through WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
# and waits for DevToolsActivePort. WebView2 ignores that variable when the app sets browser
# arguments itself, so the app (test builds, `webdriver` feature, src-tauri/src/window.rs)
# appends it when TAURI_WEBVIEW_AUTOMATION=true. These launches set both variables by hand and
# show whether the port opens, whether the app stays up, and which processes WebView2 starts.
# The app already passes the quiet switches below; the second launch passes them again, as a
# control. Each launch counts the blocked connections in its own time window (zero egress).
$diag = Join-Path $Out "diagnostics"
New-Item -ItemType Directory -Force -Path $diag | Out-Null
$appData = Join-Path $env:LOCALAPPDATA "io.veldris.hearthsuite"
$quiet = "--disable-background-networking --disable-component-update --disable-domain-reliability " +
  "--disable-sync --no-pings --disable-client-side-phishing-detection --disable-default-apps " +
  "--no-first-run --metrics-recording-only"

function Get-WebViewTree([int] $rootId) {
  $all = @(Get-CimInstance Win32_Process)
  $ids = [System.Collections.Generic.HashSet[int]]::new()
  [void] $ids.Add($rootId)
  do {
    $added = $false
    foreach ($proc in $all) {
      if ($ids.Contains([int] $proc.ParentProcessId) -and $ids.Add([int] $proc.ProcessId)) { $added = $true }
    }
  } while ($added)
  $all | Where-Object { $ids.Contains([int] $_.ProcessId) } |
    Select-Object Name, ProcessId, ParentProcessId, CommandLine
}

function Invoke-DirectProbe([string] $name, [string] $browserArgs, [int] $port) {
  Write-Step "Diagnostic launch '$name' (WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=$browserArgs)"
  $report = [ordered]@{ name = $name; browser_args = $browserArgs }
  $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $browserArgs
  $env:TAURI_WEBVIEW_AUTOMATION = "true"
  $start = Get-Date
  $proc = Start-Process $app.FullName -PassThru `
    -RedirectStandardError (Join-Path $diag "$name-stderr.txt") `
    -RedirectStandardOutput (Join-Path $diag "$name-stdout.txt")
  Remove-Item Env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS, Env:TAURI_WEBVIEW_AUTOMATION
  $version = $null
  for ($i = 0; $i -lt 30 -and -not $version; $i++) {
    Start-Sleep -Seconds 1
    try { $version = Invoke-RestMethod "http://127.0.0.1:$port/json/version" -TimeoutSec 2 } catch { }
  }
  $report.debug_port_answered = [bool] $version
  $report.browser = if ($version) { $version.Browser } else { $null }
  $report.seconds_to_port = if ($version) { [int] ((Get-Date) - $start).TotalSeconds } else { $null }
  if (-not $version) { Start-Sleep -Seconds 5 }
  $proc.Refresh()
  $report.app_alive = -not $proc.HasExited
  $report.app_exit_code = if ($proc.HasExited) { $proc.ExitCode } else { $null }
  $report.processes = @(Get-WebViewTree $proc.Id)
  $report.devtools_active_port_files = @(Get-ChildItem $appData -Recurse -Filter DevToolsActivePort -ErrorAction SilentlyContinue |
    ForEach-Object { @{ path = $_.FullName; content = (Get-Content $_.FullName -Raw) } })
  $report.webview_data = @(Get-ChildItem $appData -Recurse -Depth 2 -ErrorAction SilentlyContinue |
    ForEach-Object { $_.FullName.Substring($appData.Length) })
  # Let background traffic show up for a further 20 seconds before closing.
  Start-Sleep -Seconds 20
  foreach ($p in @($report.processes | Sort-Object ProcessId -Descending)) {
    Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue
  }
  Start-Sleep -Seconds 3
  $report.blocked = @(Get-WinEvent -FilterHashtable @{ LogName = "Security"; Id = 5156, 5157; StartTime = $start } -ErrorAction SilentlyContinue |
    ForEach-Object {
      $x = [xml]$_.ToXml(); $data = @{}
      foreach ($d in $x.Event.EventData.Data) { $data[$d.Name] = $d.'#text' }
      [pscustomobject]@{ Time = $_.TimeCreated.ToString("o"); Event = $_.Id; Application = [IO.Path]::GetFileName($data.Application); Destination = $data.DestAddress; Port = $data.DestPort; Direction = $data.Direction }
    } |
    Where-Object { $_.Application -match '^(msedgewebview2|hearth-desktop)\.exe$' -and $_.Destination -notmatch '^(127\.|::1$|0\.0\.0\.0$|::$)' -and $_.Direction -match '14593|Outbound' })
  $report.blocked_count = $report.blocked.Count
  $report | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $diag "$name.json")
  Write-Step ("  port answered: {0}; app alive: {1}; WebView2 processes: {2}; blocked connections: {3}" -f
    $report.debug_port_answered, $report.app_alive, @($report.processes | Where-Object Name -eq "msedgewebview2.exe").Count, $report.blocked_count)
  $report
}

try {
  $probeDefault = Invoke-DirectProbe "port-only" "--remote-debugging-port=9222" 9222
  $probeQuiet = Invoke-DirectProbe "port-and-quiet" "--remote-debugging-port=9223 $quiet" 9223
  $results.diag_direct_port = "default args: $($probeDefault.debug_port_answered); quiet args: $($probeQuiet.debug_port_answered)"
  $results.diag_blocked = "default args: $($probeDefault.blocked_count); quiet args: $($probeQuiet.blocked_count)"
}
catch {
  $results.diag_direct_port = "probe error: $($_.Exception.Message)"
}
# The journeys start from a clean profile; the probes must not leave one behind.
Remove-Item (Join-Path $env:APPDATA "Hearth"), $appData -Recurse -Force -ErrorAction SilentlyContinue

# msedgedriver writes a verbose log through this wrapper (tauri-driver passes --port and --host).
$wrapper = Join-Path $driverDir "msedgedriver-verbose.cmd"
Set-Content -Path $wrapper -Encoding ascii -Value "@`"$edgeDriver`" %* --verbose --log-path=`"$(Join-Path $diag 'msedgedriver.log')`""

$driverLog = Join-Path $Out "tauri-driver.log"
$driver = Start-Process tauri-driver -ArgumentList @("--port", "4444", "--native-driver", "`"$wrapper`"") `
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
  # The app's event log records fixed events only (no content or key material).
  Copy-Item (Join-Path $env:APPDATA "Hearth\logs") (Join-Path $diag "hearth-logs") -Recurse -ErrorAction SilentlyContinue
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
      ProcessId   = [int]$data.ProcessID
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
# The same attempts, grouped, in the job log: the artefact is not always reachable.
@($attempts) | Group-Object Application, Destination, Port, Event | Sort-Object Count -Descending |
  ForEach-Object { Write-Step ("  egress {0}x {1}" -f $_.Count, $_.Name) }
# Host names those processes looked up (DNS client event 3006 records each query).
$egressPids = @($attempts | ForEach-Object ProcessId | Sort-Object -Unique)
if ($egressPids.Count -gt 0) {
  Get-WinEvent -FilterHashtable @{ LogName = "Microsoft-Windows-DNS-Client/Operational"; Id = 3006; StartTime = $auditStart } -ErrorAction SilentlyContinue |
    Where-Object { $egressPids -contains $_.ProcessId } |
    ForEach-Object { ([xml]$_.ToXml()).Event.EventData.Data | Where-Object Name -eq "QueryName" | ForEach-Object '#text' } |
    Group-Object | Sort-Object Count -Descending |
    ForEach-Object { Write-Step ("  dns {0}x {1}" -f $_.Count, $_.Name) }
}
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
# A raw 32-byte file in the data directory is the shape of a seed in the clear.
# The sealed seed (identity.sealed, 66 bytes of ciphertext) is expected.
$suspect = @(Get-ChildItem $dataDir -File -Recurse -ErrorAction SilentlyContinue |
  Where-Object { $_.Name -eq "identity.seed" -or $_.Length -eq 32 })
if ($suspect.Count -eq 0) {
  $results.no_plaintext_seed = "PASS"
} else {
  $results.no_plaintext_seed = "FAIL: $($suspect.FullName -join ', ')"
  $failed = $true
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
