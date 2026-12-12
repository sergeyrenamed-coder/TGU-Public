# Android DPI Lab — experimental

Separate branch; Direct Engine unchanged. No remote proxy, no remote VPN server.
Native TUN forwarding uses HevSocks5Tunnel 2.21.0 (MIT, pinned AAR SHA-256; fetch with `cd android && bash scripts/fetch-dpi-adapter.sh` before local Gradle build). RNMD implementation: authenticated loopback SOCKS5, protected TCP/UDP sockets, TLS ClientHello record fragmentation, selected apps only. It is not a custom TCP/IP stack or Rust implementation yet.

1. Open DPI Lab from home, select installed YouTube/Discord (Chrome and Firefox optional).
2. Start, approve Android VPN. Test playback and Discord messages. UDP/443 suppression is per selected apps; voice UDP other ports is forwarded, untested.
3. If unsuccessful, stop, change Split 1/2/8, restart. Control mode disables splitting; optionally toggle UDP/443 suppression separately.
4. Send screenshot of counters and symptoms on Wi-Fi/mobile. Counters are local, not proof of service reachability.
5. Stop DPI to restore ordinary routes. Android permits one VPN at a time; user consent required. Games and Telegram excluded by allowlist. No automatic start, no remote telemetry.

Limitations: no adaptive strategy selection, IP-level blocking cannot be solved by TLS splitting, no low-level desync, no domain classifier inside selected apps, app list fixed, no real device validation. The adapter AAR is external code, not an external network relay. No public release.

Experimental APK requires Android 10 (API 29) or later, matching the pinned TUN adapter. The Direct-only branch retains its original API 26 minimum.

The VPN now derives IPv6 availability from the selected physical link at startup. It does not advertise an IPv6 default route on IPv4-only links, unless IPv6 is required for the configured DNS servers. Restart DPI Lab when changing physical networks. No IPv6 bypass is enabled for captured apps.
