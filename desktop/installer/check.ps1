$ErrorActionPreference = 'Stop'
$compiler = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Inno Setup 6\ISCC.exe'
if (!(Test-Path $compiler)) {
    choco install innosetup --yes --no-progress --version=6.4.3
    if ($LASTEXITCODE) { throw 'Inno Setup installation failed' }
}
$bundleRoot = 'installer/generated/packet'
$bundle = Get-Content "$bundleRoot/catalog.json" -Raw | ConvertFrom-Json
foreach ($f in $bundle.files.PSObject.Properties) {
    if ((Get-FileHash (Join-Path $bundleRoot $f.Name)).Hash -ne $f.Value) { throw "Installer input mismatch: $($f.Name)" }
}
& $compiler 'installer\TGU.iss'
if ($LASTEXITCODE) { throw 'Installer compilation failed' }
$payload = (Resolve-Path 'installer\out\TGU-Desktop-Payload-x64.exe').Path
$csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (!(Test-Path $csc)) { throw '.NET Framework C# compiler not found' }
$setup = Join-Path (Split-Path $payload) 'TGU-Desktop-0.4.9-Setup-x64.exe'
$manifest = (Resolve-Path 'src-tauri\windows\app.manifest').Path
$icon = (Resolve-Path 'src-tauri\icons\icon.ico').Path
$appIcon = (Resolve-Path 'installer\generated\brand\app-icon.png').Path
$source = (Resolve-Path 'installer\Setup.cs').Path
& $csc /nologo /target:winexe /platform:x64 /optimize+ /codepage:65001 /reference:System.dll /reference:System.Core.dll /reference:System.Drawing.dll /reference:System.Windows.Forms.dll "/win32manifest:$manifest" "/win32icon:$icon" "/resource:$payload,TguPayload" "/resource:$icon,TguIcon" "/resource:$appIcon,TguAppIconPng" "/out:$setup" $source
if ($LASTEXITCODE -or !(Test-Path $setup)) { throw 'Custom installer compilation failed' }
$root = Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'com.rnmdteam.tgu.desktop'
$bin = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'TGU Desktop'
$packet = Join-Path $root 'dpi\flowseal-2.0.0'
if ((Test-Path $root) -or (Test-Path $bin)) { throw 'Only run this test in an empty runner profile' }
function Invoke-SetupCheck([string]$File, [string]$Label) {
    $log = Join-Path $env:RUNNER_TEMP "$Label.log"
    $proc = Start-Process -FilePath $File -ArgumentList "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG=`"$log`"" -PassThru -Wait
    if ($proc.ExitCode -ne 0) {
        if (Test-Path $log) { Get-Content $log -Tail 30 }
        throw "$Label failed with exit code $($proc.ExitCode)"
    }
}
function Assert-PacketFiles {
    if (!(Test-Path "$bin\tgu-desktop.exe")) { throw 'App missing' }
    if ((Get-FileHash "$packet\catalog.json").Hash -ne $env:TGU_PACKET_CATALOG_SHA256) { throw 'Wrong catalog' }
    $catalog = Get-Content "$packet\catalog.json" -Raw | ConvertFrom-Json
    if (@($catalog.profiles.PSObject.Properties).Count -ne 15) { throw 'Wrong strategy count' }
    foreach ($f in $catalog.files.PSObject.Properties) {
        if ((Get-FileHash (Join-Path $packet $f.Name)).Hash -ne $f.Value) { throw "File mismatch: $($f.Name)" }
    }
}
Invoke-SetupCheck $setup 'fresh'
Assert-PacketFiles
'keep' | Set-Content "$root\user-settings-test.json"
'keep' | Set-Content "$packet\unrelated-test.txt"
'damaged' | Set-Content "$packet\catalog.json"
'damaged' | Set-Content "$packet\bin\cygwin1.dll"
Invoke-SetupCheck $setup 'repair'
Assert-PacketFiles
if ((Get-Content "$root\user-settings-test.json") -ne 'keep') { throw 'User data changed' }
$uninstaller = Get-ChildItem "$bin\unins*.exe" | Select-Object -First 1
Invoke-SetupCheck $uninstaller.FullName 'uninstall'
if ((Test-Path "$bin\tgu-desktop.exe") -or (Test-Path "$packet\catalog.json")) { throw 'Removal failed' }
if ((Get-Content "$root\user-settings-test.json") -ne 'keep' -or (Get-Content "$packet\unrelated-test.txt") -ne 'keep') { throw 'User files removed' }
Write-Host 'PASS: fresh setup, 15 profiles, hashes, repair, uninstall, existing files preserved'
Get-FileHash $setup -Algorithm SHA256
