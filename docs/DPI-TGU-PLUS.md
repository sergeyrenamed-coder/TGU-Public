# DPI — TGU+ stable candidate

Android 10+ (existing TUN adapter minimum). No external relay. The home screen
shows DPI only after the current RNMD ID user's existing active TGU_PLUS_LIFETIME
entitlement is verified over the server API. The VPN service independently
checks the entitlement before creating the proxy/TUN and every 60 seconds
afterwards; sign-out/account change is detected by its status tick. A failed
license request denies access (no offline grace period). This is client-side
feature gating, not tamper-proof DRM. No backend schema or policy changes.

Automatic profile starts with the device-tested TLS Micro 4 B for media,
switches only after two observed failures to 2, 8, 16 B; no 32 B profile or
TLS-only probe hints. Other recognized traffic retains Combined SNI. UDP/443
is suppressed for sessions with YouTube/browsers selected; Discord-only does
not suppress it. The previous research modes are no longer exposed in the
stable UI. Telegram Direct remains independent.

Verify signed-in active Plus, Free, expired entitlement, sign-out while DPI
is active, API unavailable, user change, YouTube/Discord together, and
upgrade compatibility before publishing an APK. CI unit tests are not
a substitute for those physical-device/account tests.

## Background authentication fix
RNMD Auth uses `enableLifecycleCallbacks = false` with automatic token refresh
because the foreground VPN service outlives the UI. A transient initializing or
refresh-failure state no longer immediately stops a previously verified session.
A new start still needs a server-verified entitlement; periodic verification
waits at most 15 seconds for a usable session per check, and failed verification
stops DPI. Explicit sign-out or account change stops it on the service tick.
No permanent local Plus flag is used.
