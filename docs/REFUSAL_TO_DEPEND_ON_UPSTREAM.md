# Refusal to depend on Upstream

Experimental Direct mode, no release. Android: Home switch when stopped. Windows: Settings → Direct, save while stopped. Start TGU and apply the existing local proxy link. Direct uses existing direct Telegram WebSocket and TCP transports, disables external MTProto/SOCKS5 selection for the local engine, Cloudflare relay and background upstream failover. Existing saved profiles are not deleted. Disable Direct and restart to restore normal routing. Explicit catalog/diagnostic operations are separate from the Telegram data path.

This is a routing isolation experiment, not a new DPI bypass. A listener running is not proof of Telegram connectivity. Complete IP blocking can prevent all direct routes. No claim of working on a specific ISP. Hybrid mode, persistent per-network route memory and DPI changes are not included.

Manual acceptance: on Wi-Fi and mobile, enable Direct, start listener, test messages/media, inspect route logs and network captures for no third-party relay, switch networks, test complete failure (no upstream fallback), restart, disable Direct and confirm normal proxy mode works. Windows also test persisted profile restoration and tray exit. Do not publish a release before real-device checks.
