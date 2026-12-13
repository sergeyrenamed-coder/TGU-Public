# TGU Desktop — Windows DPI Lab (stage 1)

Experimental x64 build. Telegram Direct remains unchanged. This is a driver
smoke test, not a traffic bypass. It neither receives nor injects packets.

## Test
1. Download the **TGU-Desktop-DPI-Lab** artifact from the branch CI, not the
   standalone portable EXE. Extract the entire folder in a trusted directory.
2. Launch TGU normally, sign into your own RNMD ID with an active TGU+ entitlement.
3. Open DPI Lab and click Проверить. If access is denied (Win32 5), fully quit
   via the tray, then run the extracted EXE as administrator on a test PC/VM.
   Do not disable Secure Boot, antivirus or driver signature enforcement.
4. Send a screenshot showing the DLL, SYS, Open/Close and Win32 error results.
5. The handle is closed immediately. No routing changes, packet capture,
   persistent filters or modification of Telegram Direct are made by this test.
   WinDivert may install its driver service on demand.

## Components and trust
The x64 DLL and driver are taken from the official pinned WinDivert v2.2.2
release, with Windows Authenticode validation of the driver in CI and the
upstream archive SHA256 recorded. Upstream does not provide a digest in the
release API. The original archive is included for licensing information;
source is available at https://github.com/basil00/WinDivert/tree/v2.2.2.
Review redistribution obligations before public release.

Tauri backend rechecks RNMD ID server entitlement before the probe.
This lab temporarily requires manual administrator launch; a dedicated,
least-privilege helper is a later production requirement.

Next stage: implement and test the actual Windows transport and TLS strategy
separately. The current proof of readiness does not establish YouTube or Discord
playback.

## Stage 2 — explicit TLS stream test (no administrator required)

The WinDivert probe remains separate. Do not run elevated just to use TLS Lab.
TLS-record expansion changes stream length, so this build uses a normal TCP relay
rather than unsafe raw packet replacement. No system proxy, DNS or firewall settings
are modified. The loopback server only accepts CONNECT to allowlisted YouTube and
Discord hosts on TCP 443; other browser traffic is DIRECT via PAC. No TLS termination.

1. Run TGU normally, sign into TGU+, open DPI Lab, choose Direct or TLS Micro 4 B,
   click Включить. Other target hosts use Combined SNI except in Direct control.
2. In PowerShell, launch Chrome with a separate throwaway profile:

```powershell
$chrome = Join-Path $env:ProgramFiles 'Google/Chrome/Application/chrome.exe'
if (!(Test-Path $chrome)) { $chrome = Join-Path ${env:ProgramFiles(x86)} 'Google/Chrome/Application/chrome.exe' }
& $chrome "--user-data-dir=$env:TEMP\TGU-DPI-Chrome" "--proxy-pac-url=http://127.0.0.1:18439/proxy.pac" "--disable-quic" "https://www.youtube.com/"
```

For Edge use msedge.exe under Program Files (x86)/Microsoft/Edge/Application,
with a different --user-data-dir. Open https://discord.com/app for web Discord.
If the browser is running in this test profile, close it before changing settings.
Do not change global proxy settings. Close the test browser when done.

Compare Direct and TLS Micro 2/4/8/16 B on actual video playback, not merely the
CONNECT counter. Reopen test browser between modes to avoid reused connections.
TLS split counts completed fragmented first records; writes are socket writes,
not physical packets or proof of media success. A zero split count can indicate
an unrecognized or partial ClientHello. No credentials, packet payloads or host
logs are stored by this lab. Normal browser caches may still exist.

The relay is tied to the current TGU+ account, rechecked every 60 s; it stops on
failed verification, sign-out or explicit tray exit. Stopping closes test tunnels.
The local port is accessible to local processes but only allows the listed hosts.
Transparent WinDivert redirection, native Discord and UDP/voice remain unimplemented.

## Stage 2.1 — troubleshooting
The PAC now also sends exactly example.com through the relay as an unmodified TCP control, independent of the selected strategy. Open https://example.com in the isolated browser, then https://www.youtube.com and https://discord.com/app. Reopen the browser between modes. The in-memory rolling journal keeps the last 40 connection-stage messages by service group (no raw hostnames, TLS payloads, credentials or URLs), distinguishes socket direction and Windows errors, and reports actual forwarded bytes and first upstream response classification. Clean EOF is counted separately from I/O failures. A response is not proof of successful TLS or video playback. Copy the journal for diagnosis. No transparent interception or new bypass strategy in this build.
