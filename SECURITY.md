# Security

## What the app stores

Paths below are relative to the selected data folder. The pointer is stored in %LOCALAPPDATA%\SoundCloudRS\storage.txt. SC_DATA_DIR overrides the selection.

- `session.bin` — DPAPI-encrypted JSON with a
  SoundCloud access token. DPAPI binds it to the current Windows user.
- `settings.json` — volume, cache limit, public
  `client_id`. No credentials.
- `cache\audio` — cached audio for playback, including protected streams.
- `warp.bin` contains the device token and private key protected by Windows DPAPI. Legacy plaintext files are converted on successful load. If conversion fails the original remains unchanged and may still contain plaintext. An unreadable file blocks automatic re-registration.
- `dislikes.json` contains track IDs and related recommendations.
- No telemetry, no crash reporting, no analytics.

## Updates

The player checks GitHub Releases for new versions. Automatic installation is opt-in. The updater verifies the versioned portable EXE against a detached ECDSA P-256 signature using the embedded public key. The signature covers the filename and SHA-256 digest. It does not sign the ZIP or provide Windows Authenticode. Never distribute the private signing key or its backup.

## Browser OAuth (experimental)

SC_OAUTH_CONFIG points to a private, user-provided application registration outside the repository. Never ship this file or include a client secret in the executable. This local developer setup is unsuitable for distributing shared credentials. Use a confidential backend for a distributed client.
Only a loopback callback with matching state is accepted. The code is exchanged using PKCE. The public and player APIs must confirm the same user before persistence. Legacy Firefox diagnostics remain separate.

## Fallbacks

- WebView2 opens a private SoundCloud sign-in window; the app only intercepts
  the OAuth callback code and exchanges it with PKCE.
- Token paste accepts a SoundCloud `oauth_token` or a Cookie header fragment.

## DPI bypass

- Runs entirely inside the app process as a loopback HTTP proxy on
  `127.0.0.1` with a random port.
- Accepts only `CONNECT` requests for trusted SoundCloud hosts on port 443;
  every other target is rejected.
- Does not decrypt or modify TLS. When enabled the app tries WARP first. On the direct path it tries a normal handshake; only when
  no ServerHello arrives does it retry with the ClientHello split into two TCP
  segments (with `TCP_NODELAY` and a short pause) to keep SNI out of a single
  packet.
- Installs nothing system-wide: no drivers, services, routes, or firewall rules.
  The proxy terminates with the process.
- It is scoped to the app's own HTTP client; other applications are unaffected.

## Track likes in WebView2

The app creates a private, incognito WebView2 child for a single like or unlike and loads the track page off-screen with the SoundCloud web session, so the native page and DataDome scripts perform the action. The `oauth_token` is placed in that temporary WebView profile as a cookie for `.soundcloud.com`; it does not enter injected scripts, URLs, or logs, and the incognito profile is discarded when the operation finishes. The page audio is muted in Chromium and blocked by an initialization script so loading a track cannot play sound. The app locates the page's own like button, clicks it only when the current state differs from the requested one, and then confirms membership in the signed-in account's likes before reporting success. Verification URLs are transient and restricted to HTTPS challenge providers (`*.captcha-delivery.com` / `*.datadome.co`). Automatic verification runs only in that same hidden-offscreen WebView2 using browser-level input events; no external captcha service or third-party request is used. A small bridge receives the challenge result only from trusted challenge origins, validates that the value is a `datadome` cookie, and sets it for `.soundcloud.com` (Secure, SameSite=Lax). Raw cookies are not logged. If automatic verification fails or the challenge type is unsupported, verification falls back to user input. Closing the window cannot undo an already submitted request.

## Reporting

Use **Security → Report a vulnerability** on GitHub if private reporting is enabled. If unavailable, ask the maintainer for a private channel without disclosing details. Never post credentials, session files, signed URLs, private keys or personal data in issues. Include the version and sanitized reproduction steps.

## Release verification

Compare SHA-256 values with SHA256SUMS.txt from the release. Checksums detect changes to files but do not authenticate the publisher. The Windows build is unsigned.
