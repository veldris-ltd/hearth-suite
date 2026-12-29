# Prepare a GitHub Actions runner to sign with Azure Artifact Signing (P15.2, AC-DESK-4).
#
# Signs the job in to Azure with its GitHub identity token, so no Azure secret is stored,
# fetches Microsoft's signing client at a pinned hash, and writes the settings that
# windows-sign.ps1 reads. Run it just before the installers are made: the sign-in is short-lived.
#
#   AZURE_CLIENT_ID, AZURE_TENANT_ID   the app registration that trusts this repository's
#                                      release-signing environment
#   AZURE_SIGNING_ENDPOINT             for example https://neu.codesigning.azure.net
#   AZURE_SIGNING_ACCOUNT, AZURE_SIGNING_PROFILE
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$ClientVersion = "1.0.151"
$ClientSha256 = "35375a4bc4e1102da729fc3d8d9925f774c3baae6b8b7ff6398d948ca9ab0d8a"

foreach ($name in "AZURE_CLIENT_ID", "AZURE_TENANT_ID", "AZURE_SIGNING_ENDPOINT", "AZURE_SIGNING_ACCOUNT",
  "AZURE_SIGNING_PROFILE", "ACTIONS_ID_TOKEN_REQUEST_URL", "ACTIONS_ID_TOKEN_REQUEST_TOKEN") {
  if (-not [Environment]::GetEnvironmentVariable($name)) { throw "$name is not set" }
}

$dir = Join-Path $env:RUNNER_TEMP "artifact-signing"
New-Item -ItemType Directory -Force $dir | Out-Null
$package = Join-Path $dir "client.zip"
Invoke-WebRequest -OutFile $package `
  "https://api.nuget.org/v3-flatcontainer/microsoft.artifactsigning.client/$ClientVersion/microsoft.artifactsigning.client.$ClientVersion.nupkg"
if ((Get-FileHash $package -Algorithm SHA256).Hash -ne $ClientSha256) {
  throw "the signing client does not have the pinned SHA-256"
}
Expand-Archive -Force $package (Join-Path $dir "client")
$dlib = Join-Path $dir "client\bin\x64\Azure.CodeSigning.Dlib.dll"

# Only the Azure CLI session made below may be used: anything else would wait or prompt.
$metadata = Join-Path $dir "metadata.json"
@{
  Endpoint               = $env:AZURE_SIGNING_ENDPOINT
  CodeSigningAccountName = $env:AZURE_SIGNING_ACCOUNT
  CertificateProfileName = $env:AZURE_SIGNING_PROFILE
  ExcludeCredentials     = @(
    "EnvironmentCredential", "WorkloadIdentityCredential", "ManagedIdentityCredential",
    "SharedTokenCacheCredential", "VisualStudioCredential", "VisualStudioCodeCredential",
    "AzurePowerShellCredential", "AzureDeveloperCliCredential", "InteractiveBrowserCredential"
  )
} | ConvertTo-Json | Set-Content -Encoding ascii $metadata

$token = (Invoke-RestMethod -Headers @{ Authorization = "bearer $env:ACTIONS_ID_TOKEN_REQUEST_TOKEN" } `
    -Uri "$env:ACTIONS_ID_TOKEN_REQUEST_URL&audience=api://AzureADTokenExchange").value
Write-Host "::add-mask::$token"
az login --service-principal --username $env:AZURE_CLIENT_ID --tenant $env:AZURE_TENANT_ID `
  --federated-token $token --allow-no-subscriptions --output none
if ($LASTEXITCODE -ne 0) { throw "Azure sign-in failed" }
# GitHub's token expires within minutes. Exchange it for the signing token now, while it is
# valid; the Azure CLI keeps that one for the rest of the build.
az account get-access-token --scope "https://codesigning.azure.net/.default" --output none
if ($LASTEXITCODE -ne 0) { throw "this identity cannot get a token for the signing service" }

"HEARTH_WIN_SIGN_DLIB=$dlib", "HEARTH_WIN_SIGN_METADATA=$metadata" | Add-Content $env:GITHUB_ENV
