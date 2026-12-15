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

## Stage 3 — upstream reference packet laboratory

### Windows setup (0.4.5, x64)

Run TGU-Desktop-0.4.5-Setup-x64.exe as the intended Windows user. The default installation
writes the client to %LOCALAPPDATA%\Programs\TGU Desktop and the optional Flowseal 2.0.0
catalog to %APPDATA%\com.rnmdteam.tgu.desktop\dpi\flowseal-2.0.0. The installer fetches
four binary dependencies from upstream revision 7c8937de28e0cf6534e565f2ee3820450018e7f0,
checking SHA-256. Select the client-only installation to install without that download.
Close TGU via the tray before repair. Rerun the installer with the component selected
to restore missing or changed managed files. Keep the same Windows account when
running the client. Uninstall removes managed files and leaves user data in place.

Packet Lab requires TGU+ and an explicit manual launch with administrator rights.
Only approved assets from the pinned catalog are copied to a fresh temporary working
directory in Program Files. TGU starts winws2 directly, with no batch files, service
installation, automatic startup or background updates. The 15 imported Flowseal
profiles use upstream lists, TCP and UDP and can affect other applications. They use
the stock initial settings with game filtering disabled. Avoid simultaneous packet
engines. Stop the profile before playing games with incompatible drivers.
The seven original TGU profiles retain their TLS-only scope.

### Portable fallback

For a standalone client without the installed component, Packet Lab retains support
for a manually supplied reference package. Download the official bundle at the pinned revision:
https://github.com/bol-van/zapret-win-bundle/archive/12ca9245f2bac518ad412268e1387698f12e89d5.zip
Extract the upstream `zapret-winws` folder into `dpi/reference/` alongside the
TGU executable. Keep the existing `dpi/windows` folder from our portable artifact.
Do not use third-party repacks. The six required files are checked against the
Git blob IDs of that revision, then copied to an isolated temporary directory.
Git blob IDs are integrity identifiers, not a publisher signature. Windows driver
signature enforcement remains enabled. Do not disable Secure Boot or antivirus.

1. Stop other DPI software and the local TLS Lab. Fully exit TGU and launch
   it as administrator on your test PC (or VM). Do not use the test PAC browser.
2. In Packet Lab run HTTPS-test with the process stopped as the baseline.
3. Choose a profile, launch it explicitly, rerun HTTPS-test and use a normal
   browser for YouTube playback and Discord. Stop the profile before switching.
4. Record the three HTTP results, actual video/Discord success, and process output.
   The test uses certificate-validating Rustls, not Chrome's TLS fingerprint.
5. Stop the profile after testing. No Windows service or global proxy setting is
   created by TGU. WinDivert can install its signed driver on demand. A job object
   bounds the child process lifetime, and sign-out, tray exit and periodic failed
   license verification stop the worker. The original TGU filters are limited to outbound TLS/443
   and the explicit service hostlist; there is no QUIC or Discord voice profile yet.

The full research catalog is in WINDOWS_DPI_STRATEGIES.md. BlockCheck2 remains
an independent upstream tool for broader experiments. No profile has been
validated against the user's ISP by CI. Do not run multiple packet engines together.

## Stage 3.1 — optional Windows system PAC

1. Fully quit INCY/Happ and disable their manual proxy/PAC in Windows Settings.
   TGU refuses to overwrite an active manual proxy or existing PAC. Keep other
   packet engines stopped. Ordinary auto-detect (WPAD) is saved and temporarily
   disabled when TGU owns the PAC.
2. In TLS Lab select a strategy, check the system PAC checkbox, click Включить.
   This mode does not require elevation. Open your ordinary Chrome/Edge/Yandex
   browser; restart it if it has cached old proxy settings. In Windows Settings,
   Network & Internet > Proxy, the setup script should be enabled with a unique
   local PAC URL under 127.0.0.1:18439. Do not configure a manual proxy port.
3. Test example.com and target sites; the target HTTPS and control traffic go
   via local CONNECT, other traffic DIRECT. The system PAC includes DIRECT
   fallback if its local proxy is unavailable. It is not a privacy VPN.
4. Stop TLS Lab and verify that the previous flags and PAC URL were restored.
   Minimize to tray keeps the relay running. Sign-out, tray exit and a failed
   license verification stop the worker and restore settings. If another app
   changes the settings, TGU stops and does not overwrite that app's changes.
5. If TGU is killed, restart it to recover using its per-user recovery journal.
   This is restart-based recovery, not an always-running watchdog. If recovery
   fails, disable the TGU setup script manually in Windows proxy settings.

This mode uses WinINet per-connection options for current-user LAN settings,
not WinHTTP global settings, and does not modify VPN configuration or firewall.
It does not improve the actual TLS strategy. Apps ignoring system PAC and UDP
are outside scope. Proxy settings changes are not atomic against external apps;
this is an experimental feature and must be tested on a non-managed Windows PC.

## Stage 3.2 — TLS scope and size comparison

TLS Micro now offers 2/4/8/16/32/64/128/256/512/1024-byte record payloads.
Select an explicit scope: whole YouTube (including GoogleVideo), media only,
Discord only, both, or legacy (media Micro, other targets Combined SNI).
In non-legacy scopes, out-of-scope targets pass unchanged. Direct and Combined
are independent of scope; the example.com control is always unmodified.
The lab default selection is 128 B / whole YouTube, not a proven optimal mode.
The log distinguishes selected, planned and completed actual writes. A record
smaller than the chunk or an unrecognized/mismatched ClientHello is unchanged.
Micro uses consistent pacing (no artificial inter-write sleep) across groups.
Per-group counters separate first upstream response from ended-without-response;
pending connections are excluded from the displayed response percentage. A TLS
alert also counts as a response, not as success. Compare with real playback and
reopen the browser between tests. No changes to the system PAC implementation,
packet reference backend or Telegram Direct.

## Stage 3.3 — RNMD DoubleSplit (native experimental)

Select RNMD DoubleSplit (mode 200) in TLS Lab. This fixed profile uses 128-byte
TLS record payloads, and splits the resulting initial stream into TCP segments
of at most 64 payload bytes within each supported intercepted packet. This is
not a claim about physical wire packets or success on any ISP. Use the existing
system PAC and scope selector, or the explicit browser profile. Launch TGU as
administrator with the official bundled WinDivert DLL/driver. Stop Zapret and
other packet engines. No external winws2 process is used by this profile.

Each validated initial ClientHello opens a WinDivert NETWORK handle matching
only the exact local/remote IP and TCP port tuple of the already connected
proxy socket. Only the initial transformed stream sequence range is segmented;
retransmissions in that range are handled the same way. Later data is passed
through. On first upstream response, timeout, cancellation or socket termination,
receive is shut down, pending packets are drained and the handle closed. The
first-response timeout is 12 seconds for this mode. IPv4 DF packets without IP
options and basic IPv6 TCP packets are supported; unusual headers, fragmented
packets, authenticated TCP options, and unsupported address families are not
modified. Packet checksums are recalculated via WinDivert. No TLS termination,
remote relay, arbitrary global packet filter or modification of other flows.

Counters: attached flows, captured packets, successfully split originals,
successfully injected split pieces, passed originals, unsupported layouts and
WinDivert errors. The Group DoubleSplit count records completed TLS writes,
not proof of packet splitting. Inspect both counters and actual playback. The
preflight checks driver access, not packet correctness on Windows. Unit tests
cover TLS payload preservation, packet payload/sequence/flags, wraparound,
retransmission range and filter scoping. Verify Windows runtime in a test
network before considering any stable release. System PAC and license cleanup
remain as before. No Android or Telegram Direct changes.

## Stage 3.4 — RNMD Hybrid Engine

The new TCP Only profile preserves the original valid ClientHello, but applies
scoped WinDivert TCP segmentation to its initial bytes. Hybrid selects between
TCP Only, Combined SNI + TCP, DoubleSplit, and Direct, independently for each
service group. Twelve initial trials cycle through all four; subsequent trials
mostly choose a smoothed first-handshake-response score, with periodic
exploration. This is a lab signal, not proof of successful TLS or video.
No replay of client handshakes or retry of application requests is performed;
selection applies only to new connections. The counters reset at each start.
Packet profiles require an administrator and a valid matching ClientHello.
A profile skipped due to no recognizable ClientHello, or failed to attach,
is not treated as a completed trial. The actual packet split count may still
be zero despite an attached handle; inspect the packet counters separately.
Packet-enabled writes now concatenate the planned TLS record stream before
writing so that TCP segmentation is controlled by WinDivert, not assumed from
socket write boundaries. First-response waits in the hybrid lab are bounded.
Use the new attempts, skipped, setup errors, captured, max TCP payload and
injected segment counters to distinguish where the path fails. A zero capture
count is not evidence that the remote network rejected segmented packets.
No changes to Android, main, system PAC settings or the external reference
engine; QUIC and native voice remain out of scope.
