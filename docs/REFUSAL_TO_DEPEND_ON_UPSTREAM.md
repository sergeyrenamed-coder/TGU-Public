# Refusal to depend on Upstream

Direct is the only active routing policy in this experimental branch. Android and Windows retain the local MTProto endpoint and direct Telegram WSS/TCP transports. External MTProto/SOCKS5 and Cloudflare relay are not selected, and automatic upstream monitoring/catalog selection is disabled. Legacy profile files are retained for rollback; legacy modules remain in source but are not exposed in the application. No release publication.

Android: Home → enable → apply in Telegram. Windows: Main → enable → apply in Telegram. Diagnostics test direct network access (not proof of account login). RNMD ID is optional and unchanged. Windows tray lifecycle and local secrets are preserved.

Validate on Wi-Fi/mobile, messages/media, reconnect after network change, failure with no third-party fallback, upgrade with an existing selected proxy, and restart. Direct connectivity is not guaranteed on all networks. This is not a new DPI method.
