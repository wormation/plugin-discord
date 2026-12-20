# Discord plugin

## Verification

- Local checks: `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`.
- One test: `cargo test --locked bot::tests::wait_has_only_unbound_actions -- --exact`.
- Run `sh build.sh` from the repo root. It needs the `wasm32-unknown-unknown` target and `wasm-tools` to wrap `guest.wasm` as the root `plugin.wasm` component.
- Repack after code or manifest changes. `python3 parity.py` reads `target/discord-2.0.0.wormation-plugin` and imports fixtures from `../../wormation` by default. See README “Migration and verification” for the pack command and prerequisites. `--export-smoke smoke.json` overwrites the tracked fixture.

## Plugin contracts

- `src/lib.rs` exports the guest and defines webhook and approval fields inline. For bot changes, check both `src/schema.rs` (form) and `src/bot.rs` (validation and execution). `legacySend: true` bypasses modern bot validation and routes to `src/legacy.rs`.
- `manifest.toml` handles authentication. Bot credentials store a raw token; the host adds `Bot `. Approval credentials store the full `Bot <token>` header.
- Bot waits use the manifest’s `signed-response` grant and return before the resumption guard in `src/lib.rs`. Approval uses a separate host action, renders from the first input and passes all items through.
- Preserve `batch.offset + i` for item origins. Webhook failures abort the node even when collecting item errors; earlier sends may have succeeded. Keep automatic retries disabled in both descriptors and manifest.
