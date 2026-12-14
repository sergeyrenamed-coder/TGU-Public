# RNMD VPN Provider — Windows POC

This is an experimental companion UWP package for TGU Desktop. It uses the Windows VPN plug-in platform so a profile named RNMD VPN (Experimental) can appear in Windows Settings and can be connected/disconnected by TGU through the rnmdvpn:// protocol.

## Safety boundary of this POC

This first milestone is deliberately **not a general-purpose VPN and not a DPI bypass**.

- It installs only the test route 198.18.0.0/15 (RFC 2544 benchmarking range).
- It assigns a private test address to the virtual interface.
- The VPN plug-in sends test-route IP packets to a loopback UDP sink at 127.0.0.1:18440.
- The TGU sink only counts and drops those datagrams. It does not forward them to the Internet.
- YouTube, Discord, default routes, DNS, IPv6 and ordinary application traffic are not routed by this POC.
- Do not widen the route to 0.0.0.0/0 until a real packet-forwarding data plane, DNS handling, route exclusions, fail-safe cleanup and leak tests exist.

This proves only the Windows profile / VPN channel / TGU control path. It does not prove that the existing TLS Micro, Combined SNI or Hybrid strategies will work over this path.

## Architecture

1. TGU starts a loopback UDP test sink.
2. TGU opens rnmdvpn://connect or rnmdvpn://disconnect.
3. The packaged UWP companion uses VpnManagementAgent to manage its VPN profile.
4. Windows activates the vpnClient background task.
5. The plug-in associates a UDP transport to the local sink and starts a VPN channel with only the test route.
6. Outbound test packets are appended to the VPN send queue and counted by TGU.

The Windows VPN API requires the restricted networkingVpnProvider capability. Microsoft documents that restricted-capability packages can be sideloaded without Store approval, while Microsoft Store distribution requires a capability review. The companion package must still be signed with a certificate trusted by the test machine.

## Build prerequisites

- Windows 10/11 development machine.
- Visual Studio 2022 with Universal Windows Platform development installed.
- Windows 10/11 SDK (10.0.26100.0 or a matching installed SDK).
- .NET Native / UWP tooling provided by the Visual Studio workload.
- TGU Desktop source tree for the Tauri side.

Install the Visual Studio 2022 workload named Universal Windows Platform development and the Windows 10/11 SDK. Open RNMDVpnProvider.sln. Before packaging, right-click the RNMDVpnProvider app project, choose Publish → Create App Packages → Sideloading, and create a test signing certificate whose publisher is CN=RNMDTEAM, matching Package.appxmanifest. Then select x64 + Debug and build/deploy the app project.

Install the generated MSIX/AppX package and its test certificate on the development PC. This is a development sideload, not a production installer. Do not distribute the test certificate privately.

## Loopback development exemption

The UWP VPN plug-in connects to the local TGU UDP sink. Windows AppContainer loopback restrictions may block this in development. After installing the package, run PowerShell as Administrator:

    .\Enable-LoopbackExemption.ps1

To remove the development exemption:

    .\Remove-LoopbackExemption.ps1

This exemption is a development workaround only. A production design must not depend on an undocumented per-machine loopback exception; the local packet bridge needs a packaged/full-trust IPC design or another supported transport.

## Test

1. Build and install the companion package.
2. Start TGU Desktop as usual and open DPI Lab (TGU+).
3. Click Подключить in the RNMD VPN Provider card.
4. Open Windows Settings → Network & Internet → VPN. The profile should be visible as RNMD VPN (Experimental) and show its connection state.
5. In TGU, check whether the local UDP packet count increases when test traffic is generated for 198.18.0.0/15. The POC does not answer those packets.
6. Click Отключить in TGU and confirm the Windows VPN profile disconnects.

If the profile is absent, inspect package installation, the networkingVpnProvider capability, package publisher/certificate match and protocol registration. If connection fails, inspect the UWP VPN background-task debug output and loopback exemption.

## Next milestones

- Stage 1: profile registration, system UI visibility, connect/disconnect, safe test route.
- Stage 2: replace the UDP sink with a supported local packet bridge and implement bidirectional IP packet handling.
- Stage 3: add a real TUN-to-SOCKS/tun2socks data plane and route/DNS policy.
- Stage 4: integrate TLS Micro / Combined / Hybrid only after packet forwarding is validated.
- Stage 5: per-application routing, IPv6 policy, crash recovery, kill-switch/leak tests and installer lifecycle.

The current branch is an isolated experiment. Stable and Android code are unchanged.
