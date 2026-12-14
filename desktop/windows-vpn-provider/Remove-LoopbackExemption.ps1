$ErrorActionPreference = "Stop"
$package = Get-AppxPackage -Name "RNMDTEAM.RNMDVpnProvider" | Select-Object -First 1
if (-not $package) {
    Write-Host "RNMD VPN Provider package is not installed; nothing to remove."
    exit 0
}
$tool = Join-Path $env:WINDIR "System32\CheckNetIsolation.exe"
& $tool LoopbackExempt -d -n=$package.PackageFamilyName
if ($LASTEXITCODE -ne 0) {
    throw "CheckNetIsolation failed with exit code $LASTEXITCODE"
}
Write-Host "Development loopback exemption removed for $($package.PackageFamilyName)"
