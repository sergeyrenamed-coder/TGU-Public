# TGU Desktop 0.4.9

Windows desktop client for Telegram connectivity and optional system-wide DPI strategies.

## Branding

The Android launcher vector at `android/app/src/main/res/drawable/ic_launcher.xml` is the canonical TGU icon. CI derives the Desktop titlebar mark, multi-resolution Windows `.ico`, tray/window icon and installer artwork from that exact vector. The custom installer embeds the same 512px render to avoid low-resolution scaling.

## Stack

- Tauri 2 + Rust
- React + TypeScript + Vite
- Local MTProto relay for Telegram
- Windows Credential Manager for the local MTProxy secret
- Pinned Flowseal 2.0.0 strategy catalog for DPI mode

## Telegram proxy

TGU starts a loopback-only MTProto endpoint at `127.0.0.1:1443`. Telegram can use a selected classic MTProto or SOCKS5 upstream. The desktop Telegram proxy is not a system-wide VPN and does not route unrelated applications.

## DPI

The **DPI** page replaces the former driver-check, TLS Lab and Packet Lab screens with one control.

- The button performs an automatic scan of the 15 pinned Flowseal 2.0.0 profiles.
- Before scanning, TGU checks `example.com`, YouTube and Discord directly. If both target sites already respond, DPI remains off.
- Each profile is started separately and checked against the same targets. A profile is eligible only when the control site responds and the number of reachable target sites improves over the direct baseline.
- The first eligible profile stays active immediately. Remaining profiles are evaluated sequentially in the background, with a five-second interval while the best known profile is active. Each test can briefly disrupt existing connections; the winner is restored after each unsuccessful test. More successful targets win, with lower combined response time breaking ties. Users can stop optimization and retain the current winner or switch DPI off.
- If no profile improves connectivity, TGU leaves DPI disabled and reports that no winner was found.
- HTTP 2xx/3xx responses are only connectivity signals. They do not prove video playback, Discord voice or game compatibility.

Flowseal uses WinDivert and applies packet filtering at the Windows network level. It can affect other applications, including games and anti-cheat systems. Test carefully and turn DPI off if other software becomes unstable. No compatibility guarantee is made for games.

## Administrator permissions and installation

The Windows executable requests administrator privileges in its embedded manifest. Windows displays a UAC confirmation whenever TGU Desktop is launched. The installer places the executable in `%ProgramFiles%\\TGU Desktop`; the per-user Flowseal catalog and app data remain under `%APPDATA%\\com.rnmdteam.tgu.desktop`. This keeps the elevated executable in a protected directory while preserving the per-user strategy folder.

The custom borderless Windows setup (with an embedded silent Inno Setup installation engine) always includes the pinned Flowseal component and requires no downloads during setup. Before upgrading from an old per-user installation at `%LOCALAPPDATA%\\Programs\\TGU Desktop`, uninstall that version manually through Windows Settings. The installer never executes a legacy user-writable uninstaller with elevated rights.

## Development

Requirements: Node.js 20+, stable Rust and the Tauri 2 Windows prerequisites.

```bash
npm install
npm run tauri dev
```

On Windows, development builds also request administrator privileges because the DPI engine uses WinDivert.

## Third-party notices

The MIT notice for the adapted Android WebSocket bridge is preserved in [third_party/licenses/tg-ws-proxy-android-MIT.txt](third_party/licenses/tg-ws-proxy-android-MIT.txt). Flowseal files are imported from a pinned upstream revision; the catalog records SHA-256 hashes and CI validates bundled file hashes and the WinDivert driver signature before packaging.

## Community network

- Loads the community proxy catalog from the RNMDSTORE API first, with the canonical GitHub Raw catalog as a fallback.
- Anonymous community feedback is opt-in and disabled by default. When enabled, the client may submit proxy probe outcomes; it does not submit Telegram messages, account credentials or phone numbers.
- The API base URL is supplied to CI through the `TGU_COMMUNITY_API_BASE_URL` repository variable.
