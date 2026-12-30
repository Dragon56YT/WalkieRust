## Summary
-

## Core Checklist
- [ ] Keeps RAM/CPU overhead minimal (optional features are zero-cost when off)
- [ ] Does not block the audio callback or network voice thread
- [ ] Bilingual UI updated (`Lang.es ? "Español" : "English"`, English default)
- [ ] `cargo fmt --check`, `cargo clippy --all-targets --locked`, and `cargo test --locked -- --test-threads=2` pass (or `qa` workflow run attached)
- [ ] Authorship credits (**Dragon56YT**) and `LICENSE` preserved
