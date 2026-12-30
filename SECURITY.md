# Security Policy

## Supported Versions

Only the latest published release receives security updates.

| Version | Supported |
|---|---|
| `0.12.7` | ✅ |
| `< 0.12.7` | ❌ |

## Security Architecture

- **Transport encryption:** All P2P calls, rooms, video, chat, and file transfers run over [`iroh`](https://iroh.computer) QUIC with **TLS 1.3** end-to-end encryption.
- **Peer verification:** Each active peer displays a symmetric **BLAKE3 SAS** short code (`XXXX·XXXX`) so participants can verify there is no man-in-the-middle.
- **Local secrets:** Your private key is stored locally at `%APPDATA%\WalkieRust\identidad.key`. It is never logged, displayed, or transmitted.
- **Room tickets:** `walkie://` room links embed a CSPRNG 16-byte secret verified in constant time (`ct_eq_16`). Hosts approve or reject incoming join requests and can lock or regenerate the room link at any time.
- **File transfers:** Filenames are sanitized against path traversal, payloads are verified with **BLAKE3**, and receivers must explicitly accept incoming offers before bytes are written to disk.
- **Privacy defaults:** Camera, screen capture, desktop audio, and Debug Mode never start automatically. Diagnostic reports exclude messages, audio recordings, private keys, and room secrets.
- **Signed updates:** Release binaries are signed with `UPDATE_KEY` (`.exe.sig`) and verified cryptographically before installation.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report vulnerabilities privately via GitHub's **Security → Report a vulnerability** (private advisory) or by contacting **Dragon56YT** directly with:
1. Affected version
2. Clear reproduction steps or proof of concept
3. Potential impact

Please allow reasonable time for investigation and a patch before public disclosure.
