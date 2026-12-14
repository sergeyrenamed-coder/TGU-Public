$ErrorActionPreference = "Stop"
$package = Get-AppxPackage -Name "RNMDTEAM.RNMDVpnProvider" | Select-Object -First 1
if (-not $package) {
    throw "RNMD VPN Provider package is not installed. Install the MSIX/AppX package first."
}
$tool = Join-Path $env:WINDIR "System32\CheckNetIsolation.exe"
& $tool LoopbackExempt -a -n=$package.PackageFamilyName
if ($LASTEXITCODE -ne 0) {
    throw "CheckNetIsolation failed with exit code $LASTEXITCODE"
}
Write-Host "Development loopback exemption enabled for $($package.PackageFamilyName)"
