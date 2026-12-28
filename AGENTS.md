# Discord plugin

## Verification

- Local checks: `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`.
- One test: `cargo test --locked bot::tests::retired_operations_never_fall_back_to_sending -- --exact`.
- Run `sh build.sh` from the repo root. It needs the `wasm32-unknown-unknown` target and `wasm-tools` to wrap `guest.wasm` as the root `plugin.wasm` component.
- Repack after code or manifest changes. `python3 parity.py` reads `target/discord-3.1.0.wormation-plugin` and imports fixtures from `../../wormation` by default. See README “Migration and verification” for the pack command and prerequisites. `--export-smoke smoke.json` overwrites the tracked fixture.

## Plugin contracts

- `src/lib.rs` exports the bot, approval link and webhook actions. Keep `src/schema.rs` consistent with `src/bot.rs`, `src/bot/approval_link.rs` and `src/webhook.rs`.
- `manifest.toml` handles authentication. Bot credentials store a raw token; the host adds `Bot `.
- Use the host origin and run ID for the link. Send once per batch, preserving input items. Decisions belong to the built-in Approval node. Reject obsolete waits and legacy sends before making requests.
- Preserve `batch.offset + i` for item origins. Webhook failures abort the node even when collecting item errors; earlier sends may have succeeded. Keep automatic retries disabled in both descriptors and manifest.
