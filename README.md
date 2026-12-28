# Discord for Wormation

Install the `discord` v3.1.0 tenant package on Wormation 0.73.0+ with protocol 0.3
active, `execution-metadata` support, credential header prefixes and
`resourceAction` form conditions.
Upgrade the Admin UI, server and workers together. Verify the release checksum
and installation policy, approve `discord.com`, then approve just the bot
or webhook credential types your flows need.

### Discord Webhook (`discord.webhook`)

Copy the webhook URL from the destination channel’s **Integrations → Webhooks**
into a **Discord Webhook** credential. No bot or interaction grant is needed.
Import `smoke.json`, bind **Discord smoke webhook** to the disposable channel,
review the message and run once. Each input sends text (up to 2,000 UTF-16
units), embeds or files. Mentions are disabled by default. Optional `username`
and `avatarUrl` override the webhook identity. Output: `messageId`, `channelId`.
On failure, check the channel before retrying; earlier messages may have arrived.

### Discord (`discord.bot`)

Invite the bot with **View Channel** and **Send Messages** for the target text
channel. In **Discord Bot**, paste the raw token from the Discord Developer
Portal’s **Bot** page. Wormation adds `Bot ` automatically. Test the credential
with **Test connection** (`GET /api/v10/users/@me`). This checks authentication
without sending a message. Check channel permissions separately.

Use decimal IDs as strings. Choose **Message → Send** and supply `content`
and `channelId` (the channel ID, not the server ID) to send without pings.
For HTTP 401, check the token and remove any prefix. For HTTP 403, check
the bot’s roles and channel permission overrides.

| Resource | Operations |
|---|---|
| Message | Send, get, list, edit own message, delete, pin, unpin, react, remove own reaction, list reacting users, publish announcement, DM, poll |
| Channel | Get, list, create, update, delete, set or delete permission overwrite |
| Member | Get, list, search, set or clear nickname, add role, remove role, timeout or clear timeout, ban, unban, kick |
| Server | Get, list accessible servers |
| Role | Get, list, create, update, delete |
| Thread | Get, list active threads, create, archive, unarchive, lock, unlock, set forum tags |
| Forum | Create post |
| Invite | Get, list for channel, create, delete |
| Emoji | Get, list, create, delete |
| Ban | Get, list |
| Scheduled event | Get, list, create, update, delete |

List messages and members one page at a time (`nextBefore`, `nextAfter`).
Check Discord’s member and message content intents if fields are missing.

### Messaging and outputs

Bot and webhook sends accept `embedTitle`, `embedDescription`, `embedUrl`,
`embedImage`, `embedFooter` and a preset `embedColor`. For more control, use
`embeds` with a JSON array, for example:

```json
[{"title":"Build complete","color":5763719,"fields":[{"name":"Environment","value":"Staging","inline":true}]}]
```

The simple embed comes first. The combined limit is 10 embeds and 6,000
UTF-16 text units. `silent` suppresses push notifications. To allow explicit
mentions, set `mentionUsers` or `mentionRoles` to comma-separated decimal IDs
and include `<@123>` or `<@&456>` in content. Never populate the allowlist
from untrusted message text.

Bot sends, DMs and webhooks accept `files`, e.g.
`[{"name":"hello.txt","base64":"aGVsbG8="}]`. Use up to ten simple ASCII
filenames and keep the whole multipart request under 2 MiB. Use expressions
for workflow data. A DM opens the recipient channel then sends (8 inputs
maximum). For reactions use one Unicode emoji or `name:id`. Polls take
`question`, 2–10 newline-separated `answers`, `hours` (1–768) and `multiple`.

Select **Include operation metadata** for `_discord` on ordinary bot and
webhook outputs. Supply `linkServerId` to get `messageUrl` for individual
messages when Discord omits the guild. **Output one item per list entry**
(`splitResults`) defaults to on. Lists, reacting users and member searches
return each validated entry in order, preserving duplicates and input links.
Two messages produce two items; an empty page produces none. Each input
requests one page. Splitting stops with an error above 100,000 items or
16 MiB of serialized items across the execution. The 2 MiB response limit
per call and smaller operation and host limits still apply.

Turn the checkbox off to keep one page object per input, including empty
pages and any `nextBefore` or `nextAfter` cursor. Use `before` for the
next messages page and `after` for the next members or reacting users page.
Server and ban lists use `pageAfter` and return `nextAfter` (100 per page).
Reaction users use `after`. Member search uses `queryText`.

### Resource configuration

Use **Copy ID** in Discord Developer Mode or map list results into ID fields.
For a local channel browser, run `uv run gateway/pick.py --browser channel`.
Enter the raw bot token at the hidden prompt (or set `DISCORD_TOKEN`), then
open the printed loopback URL on the same machine. Keep that URL private:
it grants access to the bot's server and channel lists until you press Ctrl+C.
Choose a server, filter by name, category, type or ID, select a channel and
use **Copy ID**. Paste into the node's **Channel ID** text field. The helper
lists server channels, including categories, but excludes threads and DMs.
Listing a channel does not guarantee permission to post there.

For interactive discovery outside the editor run `uv run gateway/pick.py channel role`
with the raw bot token at the hidden prompt. Select a server and then its
channels and roles. Add `member` only if you intend to list the entire server
membership and have the Server Members intent. The helper prints selected
IDs as JSON; copy the relevant values to the node. It needs no running bridge.
Wormation protocol 0.3 offers static selects in guest forms. Live channel,
member and role pickers are available in the optional Discord command below.
The original channel and member operations use `serverId`. For the new
resources use `guildId` for a server and `objectId` for the individual role,
thread, emoji, event or banned user. Use `parentChannelId` for thread and
forum creation and channel invites. Invite get/delete use `inviteCode`.

**Operation options** accepts a JSON object or an expression returning one.
Examples (replace the IDs, dates and image data):

| Action | Options and other fields | Typical permission |
|---|---|---|
| Channel create/update | `{"rate_limit_per_user":10,"nsfw":false,"position":2}`; also supports `permission_overwrites` | Manage Channels |
| Channel set permission | `overwriteId` and `{"type":0,"allow":"1024","deny":"0"}` (type 0 role, 1 member) | Manage Roles |
| Role create/update | `{"name":"Support","permissions":"0","mentionable":false}` | Manage Roles; bot above target |
| Thread create | `{"name":"Investigation","auto_archive_duration":1440}`; optional `fromMessageId` | Create Public Threads |
| Forum create | `forumContent` and `{"name":"Issue","applied_tags":["123"]}` | Send Messages |
| Thread tags | `{"applied_tags":["123"]}` replaces the current tags | Manage Threads or thread owner |
| Invite create | `{"max_age":3600,"max_uses":1,"unique":true}` | Create Instant Invite |
| Emoji create | `{"name":"dev","image":"data:image/png;base64,..."}` | Create Expressions |
| Event create | `{"name":"Demo","scheduled_start_time":"2030-05-01T10:00:00Z","entity_type":2,"privacy_level":2,"channel_id":"123"}` | Create Events |

Use `reason` for supported audit entries. Check Discord permissions before
enabling moderation, especially role order and channel overrides.

### Optional Gateway service

`gateway/bridge.py` runs separately from the WASM bundle. Use a **dedicated**
Discord application with the bot and applications.commands scopes. Leave
its Interactions Endpoint URL empty so Discord delivers events over Gateway.
The bridge registers
`/wormation` in one guild and refuses to replace unrelated guild commands.

1. Copy `gateway/example.json` outside the repository. Set the guild, source
   channels and authorized slash-command users. Choose only required events.
2. Configure a Wormation incoming webhook protected by a bearer token, or
   enforce the token at an HTTPS reverse proxy. Supply `BRIDGE_CONFIG` (path),
   `DISCORD_TOKEN`, `WORMATION_WEBHOOK` and `WORMATION_BEARER` as service
   environment variables. Keep credentials out of workflows and source control.
3. Run `uv run gateway/bridge.py` under a process supervisor. Enable the
   Message Content intent for `message` and Server Members for `join`, `leave`
   and `roles`. Grant access only to intended channels.

Select `message`, `reaction`, `join`, `leave`, `roles`, `channel` (created),
`command`, `button` or `form`. The channel allowlist filters messages,
reactions and slash commands. Membership, role and channel creation events
are guild-wide. The user allowlist applies to commands and their responses.
Treat event data as untrusted. Route on `event`, `guildId` and `channelId`.
Use `/wormation action:choose` for up to five custom buttons or
`/wormation action:form` for up to five text inputs. Other actions emit
`command`. Optional channel, member and role arguments use Discord pickers.
Interactions expire after five minutes and start a new workflow via webhook;
they cannot resume a run or authorize approvals. Delivery is best
effort, with a bounded in-memory queue, no replay and no automatic retries.

### Discord Approval Link (`discord.approval_link`)

Connect **Discord Approval Link → Approval**. Select a **Discord Bot**
credential, enter the **Channel ID**, then set **Title** and optionally
**Description**. For example, use `Deploy {{ $json.version }}?` and
`Review the production release.` The bot needs **View Channel**, **Send
Messages** and **Embed Links**. Only share details suitable for the channel.

The node posts one embed with a **Review in Wormation** link button per
nonempty batch, using the first item for templates. It suppresses mentions
and forwards the original items to **Approval**. Set the reviewer, prompt
and deadline there. Only connect the protected action to **approved**.
The reviewer signs in to the correct tenant. Refresh if the request has
yet to appear. Check delivery before retrying an interrupted run.

Set `WORMATION_PUBLIC_BASE_URL` to the same HTTPS Admin UI origin on the
server and every worker. Local testing also supports `http://localhost:5173`
on the same machine. The plugin obtains this origin from execution metadata
and adds `/approvals?run=` and the current run ID. If the origin is missing
or invalid, the node fails before sending. No interaction endpoint is needed.

### Send a custom review link

Connect **Message → Send** or **Discord Webhook** before the built-in
**Approval** node. Paste this into **Content** or **Message**, replacing
the example address with your public Admin UI address:

```text
Review this request: https://wormation.example/approvals?run={{ $run.id }}
```

Wormation inserts the current run ID. The assigned reviewer signs in to the
correct tenant and decides in **Approvals**. If the message arrives before
the request opens, refresh the page. Connect the gated action only to
**approved**. Each input sends a message; the output is a message or receipt.
Reference the original input or an earlier step for the request details.

### Migration and verification

**Breaking change:** Older packages require retired host operations. Stop
new runs and finish or cancel affected work, including signed waits, before
upgrading the fleet. Install v3 and replace pinned nodes in a draft. Select
new credentials for each action. Bot tokens must omit the `Bot ` prefix.

- Replace Discord Approval Request with a review link and **Approval**.
  Remove obsolete interaction endpoint and account-link configuration.
  For standalone responses, the Gateway bridge can start a separate flow.
- Rebuild Legacy send using **Message → Send**. Check mentions and downstream
  mappings: the bot returns the message directly. Limit bot batches to 16
  inputs and HTTP bodies to 2 MiB.

- To keep the old page shape, explicitly save `splitResults: false` on the
  upgraded bot. Reopen the draft and check **Output one item per list entry**
  is off. Keep `{{ $json.messages }}`, `{{ $json.nextBefore }}` and
  `{{ $json.nextAfter }}` mappings where applicable.
- For individual items, use `{{ $json.id }}` for a message or reacting user
  and `{{ $json.user.id }}` for a member. Remove redundant list splitting.
  Check downstream writes with two entries and with an empty result, which
  skips the next action. Review message links and metadata before publishing.
- Test before publishing and resuming ingress. Check delivery before retrying
  a write. Restoring an old pin alone cannot restore retired functionality.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
sh build.sh
core=../../wormation
"$core/target/debug/wormation-server" plugin pack --manifest manifest.toml \
  --component plugin.wasm --output target/discord-3.1.0.wormation-plugin
python3 verify_v1.py --wormation "$core"
python3 parity.py --wormation "$core"
uv run --with discord.py==2.7.1 python -m unittest discover gateway
```

The fixtures use Docker, Node, the core UI’s `buf`, the debug server and the
isolated `mock_worker.py` build. They check installed requests on loopback,
including the review link and approval resume. Pass `--previous-bundle
/path/to/discord-2.0.0.wormation-plugin` to `parity.py` to verify rejection
of a retired bundle. Use `--bundle PATH --export-smoke smoke.json` for a CI
candidate or `--marketplace` for a published release. The tag workflow
uses the shared [release action](https://github.com/wormation/plugin-release-action).
Pin both workflows to the same reviewed revision. Its packer and independent
verifier must support `execution-metadata` (Wormation 0.73.0+).
