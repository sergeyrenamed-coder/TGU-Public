# RNMD VPN Provider POC

The Windows VPN Platform route is being tested as a separate packaged companion app, not as a direct Win32/Tauri call. The TGU UI can request connect/disconnect through the registered rnmdvpn:// protocol.

## Important platform constraints

- Windows.Networking.Vpn requires the restricted networkingVpnProvider capability.
- The VPN profile must reference the companion package family name.
- A VPN plug-in is invoked as a vpnClient background task and implements IVpnPlugIn.
- The plug-in creates a VPN channel and supplies a transport. This POC uses a loopback UDP transport only for a safe test route.
- The restricted capability can be used in a sideloaded test package without Store approval; Store publication requires capability review.
- The profile is made visible in Windows VPN UI by setting RequireVpnClientAppUI = true.

## Scope of this commit

Only 198.18.0.0/15 is routed. The TGU-side UDP receiver counts packets and discards them. No default route or DNS settings are changed. This is intentionally a profile/channel smoke test, not a functioning Internet VPN.

See the companion package README for build, certificate and loopback-exemption steps.
