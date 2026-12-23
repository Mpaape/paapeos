# Checks a directory of winget manifests with winget itself, installed first
# where the runner has none. usage: _winget.ps1 <directory>
param([Parameter(Mandatory)] [string] $Manifests)
$ErrorActionPreference = "Stop"

if (-not (Get-Command winget -ErrorAction SilentlyContinue)) {
  # https://learn.microsoft.com/windows/package-manager/winget/#install-winget
  Install-PackageProvider -Name NuGet -Force | Out-Null
  Install-Module -Name Microsoft.WinGet.Client -Force -Repository PSGallery
  Repair-WinGetPackageManager -AllUsers
  $env:PATH += ";$env:LOCALAPPDATA\Microsoft\WindowsApps"
}
winget --version
winget validate --manifest $Manifests --disable-interactivity
# A warning has a code of its own: what is sent to Microsoft has none.
if ($LASTEXITCODE -ne 0) { throw "winget refuses the manifests: exit code $LASTEXITCODE" }
