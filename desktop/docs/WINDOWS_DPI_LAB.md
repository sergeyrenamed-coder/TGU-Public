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
