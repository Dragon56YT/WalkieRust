# Contributing to WalkieRust

Thank you for your interest in contributing to **WalkieRust**!

## Core Principles

Every change is evaluated against two non-negotiable goals:

1. **Ultra-low RAM & CPU** — Optional features (echo cancellation, noise suppression, screen sharing, camera, desktop audio, Debug Mode) must have **zero overhead when disabled**. Avoid heavy dependencies, background polling, GPU contexts, and unnecessary per-frame allocations.
2. **Ultra-low latency** — Keep voice on the highest-priority path. Never block the audio callback or network voice thread with UI work, video decoding, or file I/O.

## Development Workflow

1. Fork the repository and create a branch from `main`.
2. Make focused, well-scoped changes. Keep UI changes compatible with Slint's `renderer-software` backend (no blurs, shadows, or infinite idle animations).
3. Keep bilingual UI strings in sync (`Lang.es ? "Español" : "English"` in `ui/*.slint`, with **English as the default**).
4. Add unit or E2E tests for pure logic, protocol framing, or bug regressions.
5. Run checks before opening a pull request:
   ```bash
   cargo fmt --check
   cargo clippy --all-targets --locked
   cargo test --locked -- --test-threads=2
   ```
   *(If you do not have MSVC Build Tools locally, you can run the manual `qa` workflow in GitHub Actions on your fork.)*

## Pull Request Guidelines

- Write PR titles and descriptions in **English**.
- Clearly summarize what changed and why.
- Include screenshots if you changed the UI (or attach artifacts from the `qa` workflow).
- Do not remove, hide, or alter original authorship credits (**Dragon56YT**) or `LICENSE`.

## Issue Reports

When reporting a bug, please include:
- WalkieRust version (e.g., `0.12.7`)
- Windows version and audio/camera hardware involved
- Steps to reproduce
- Optional sanitized report from **Settings → Diagnostics → Report (.txt)** or **Debug Mode** *(these reports never include messages, secret keys, or invite secrets)*.

## License Notice

By submitting a contribution, you agree that your work may be distributed under the terms of the project [LICENSE](LICENSE).
