# TGU Desktop — DPI (0.4.9)

The DPI page is a single on/off control backed by the pinned Flowseal 2.0.0 strategy catalog. The former driver-check and local TLS Lab screens are no longer part of the Desktop interface.

## Install and permissions

1. Run `TGU-Desktop-0.4.9-Setup-x64.exe`.
2. The installer places the application in `%ProgramFiles%\\TGU Desktop` and keeps the strategy catalog in `%APPDATA%\\com.rnmdteam.tgu.desktop\\dpi\\flowseal-2.0.0`.
3. DPI and all its components are included and installed automatically; no component selection or download is needed.
4. TGU Desktop requests administrator privileges through its Windows application manifest. Windows shows a UAC confirmation on every launch; if it is declined, the application does not start elevated.

If upgrading from the old per-user application at `%LOCALAPPDATA%\\Programs\\TGU Desktop`, uninstall it manually via Windows Settings before running the new installer.

## Automatic strategy selection

1. Open **DPI** and press **Включить**.
2. TGU first checks `example.com`, `www.youtube.com` and `discord.com` without a Flowseal profile. If both target sites already return an HTTP 2xx/3xx response, DPI is not needed and remains off.
3. Otherwise, TGU starts each installed Flowseal profile one at a time and repeats the same HTTPS checks. A profile is considered only when the control site responds and it improves the number of reachable target sites compared with the direct baseline.
4. TGU keeps the first profile that improves the baseline without losing previously reachable targets, then checks remaining profiles sequentially in the background. More reachable targets win; lower combined response time breaks ties. The best known profile is restored after each unsuccessful test. Profiles are system-wide, so each switch may briefly interrupt existing connections.
5. Press **Оставить текущую** to end optimization and retain the best profile, or **Выключить** to stop DPI entirely. Cancellation completes after the current bounded operation; the interface shows the transition.

The scan is network-dependent and may take a few minutes. If no profile improves the direct baseline, TGU leaves DPI disabled. An HTTP response is not proof that a video plays, Discord voice works or a game is compatible; verify those applications separately.

## Scope and safety

Flowseal uses WinDivert and applies packet handling at the Windows network level. Its strategies may affect more than the browser, including games, launchers and anti-cheat software. Test on a safe connection, avoid running competitive games during initial selection, and turn DPI off if another application becomes unstable. Game compatibility is not guaranteed.

Do not disable Secure Boot, antivirus or Windows driver-signature enforcement. The catalog is pinned to a specific upstream revision; CI validates catalog and bundled binary hashes and checks the WinDivert driver signature before packaging.

## Troubleshooting

- **Flowseal component not found:** rerun the full installer to repair the included DPI component.
- **UAC was declined:** close the installer or launch TGU again and approve the Windows prompt.
- **Control site is unavailable:** check the general internet connection before running auto-selection.
- **No profile improves connectivity:** DPI remains off. This network may not benefit from the bundled strategies.
- **Other apps stop working:** return to TGU, press **Выключить**, and retest those apps. Do not leave an unstable profile running.

The Telegram MTProto proxy remains a separate TGU feature; enabling DPI does not replace or reconfigure the Telegram proxy engine.
