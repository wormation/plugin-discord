# Discord for Wormation

Install the `discord` tenant package with a Wormation server and workers newer
than v0.33.0 supporting protocol 0.3 and `signed-response` (tested at
`13652d7`). Upgrade all replicas and
activate protocol 0.3 before installation. Verify the release checksum and
installation policy, approve `discord.com`, then approve only the credentials
and operations needed by your flows. Each kind has a separate required picker.

### Discord Webhook (`discord.webhook`)

Copy the webhook URL from the destination channel’s **Integrations → Webhooks**
into a **Discord Webhook** credential. No bot or interaction grant is needed.
Import `smoke.json`, bind **Discord smoke webhook** to the disposable channel,
review the message and run once. Each input sends one nonblank message of up
to 2,000 UTF-16 units with mentions disabled. Output: `messageId`, `channelId`.
On failure, check the channel before retrying; earlier messages may have arrived.

### Discord (`discord.bot`)

Invite a bot with just the channel and server permissions required. Save
`Bot <token>` (including the prefix) in **Discord Bot**. Use decimal IDs as
strings. The default action sends `content` to `channelId` without pings.

| Resource | Operations |
|---|---|
| Message | Send, send and wait, get, list, react (one Unicode emoji or `name:id`), delete |
| Channel | Get, list, create, update, delete |
| Member | List, add role, remove role, timeout or clear timeout, ban, unban, kick |

List messages and members one page at a time (`nextBefore`, `nextAfter`).
Check Discord’s member and message content intents if fields are missing.
Grant **signed-response** for waits. Set a single `responderId`, choose
Yes/No or text, and supply exactly one input. The host parks the run until
the signed response or timeout. This response does not approve a workflow.

### Discord Approval Request (`discord.approval`)

Save `Bot <token>` separately in **Discord Approval Bot** and grant **approval**.
Set a fixed `channelId` and the `approvalNodeId` of a downstream **Approval**.
The first input supplies the message; all inputs pass through. The host binds
Approve and Reject to this run. Link the intended Discord user to the assigned
tenant approver using Wormation’s Discord account command.

For either interactive flow configure the application ID on server and workers,
the Discord interaction public key on the server and the application interaction
endpoint at `https://<server>/discord/interactions`.

### Migration and verification

Preview replacement on a draft, rebind credentials, review grants, then publish
separately. Native v1 bot sends use `legacySend: true` and preserve `channel`,
JSON `body`, query pairs and the HTTP envelope, including legacy mention behavior.
Native v2 uses resource-specific fields. Keep bot batches above 16 items, legacy
payloads or responses above 2 MiB, custom origins and outstanding waits
on their original implementation. Restore and republish the previous revision
to roll back. Never replay an uncertain write automatically.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
sh build.sh
core=../../wormation
"$core/target/debug/wormation-server" plugin pack --manifest manifest.toml \
  --component plugin.wasm --output target/discord.wormation-plugin
python3 parity.py --wormation "$core"
```

The fixture uses Docker, Node, Python `cryptography`, the core UI’s `buf`, the debug server and the
isolated `mock_worker.py` build. It compares native and installed requests
on loopback, including signed interactions. Pass `--bundle PATH --export-smoke
smoke.json` for a CI candidate. Add `--migration` once core recognizes that
exact pin, or `--marketplace` to verify a published release. The tag workflow
uses the shared [release action](https://github.com/wormation/plugin-release-action).
