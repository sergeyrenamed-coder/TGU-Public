$ErrorActionPreference = 'Stop'
$revision = '7c8937de28e0cf6534e565f2ee3820450018e7f0'
$vendor = Join-Path $env:RUNNER_TEMP 'flowseal-upstream'
git init -q $vendor
if ($LASTEXITCODE) { throw 'git init failed' }
git -C $vendor config core.autocrlf false
git -C $vendor fetch --no-tags --depth=1 https://github.com/Flowseal/zapret-discord-youtube.git $revision
if ($LASTEXITCODE) { throw 'Pinned upstream not available' }
git -C $vendor checkout -q --detach FETCH_HEAD
if ($LASTEXITCODE) { throw 'Checkout failed' }
if ((Get-AuthenticodeSignature "$vendor\bin\WinDivert64.sys").Status -ne 'Valid') { throw 'Invalid driver signature' }
node installer/prepare.mjs $vendor
if ($LASTEXITCODE) { throw 'Catalog build failed' }
node installer/brand.mjs
if ($LASTEXITCODE) { throw 'Installer branding build failed' }
$fixture = Join-Path $env:RUNNER_TEMP 'tgu-fixture'
Copy-Item 'installer/generated/packet' $fixture -Recurse
foreach ($name in 'winws2.exe','cygwin1.dll','WinDivert.dll','WinDivert64.sys') {
    Copy-Item "$vendor\bin\$name" "$fixture\bin\$name"
    Copy-Item "$vendor\bin\$name" "installer/generated/packet/bin/$name"
}
"TGU_CI_PACKET_FIXTURE=$fixture" | Out-File -FilePath $env:GITHUB_ENV -Append -Encoding utf8
