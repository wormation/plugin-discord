# Discord for Wormation

## 3.1.0

Added **Discord Approval Link**. Send one review button per batch using the
existing bot, then pass the original items to the built-in Approval node.
Surrounding whitespace is ignored when pasting a channel ID into this node.
Requires Wormation 0.73.0+ with `execution-metadata` support and
the public Admin UI origin configured on every worker.

**Breaking:** Removed Discord Approval Request, its credential, signed bot
waits and Legacy send. Finish or cancel affected runs before upgrading.
Replace pinned actions in a draft and select new credentials. Use Message →
Send or Discord Webhook to send a link to the built-in Approvals inbox.
Bot operations, webhook receipts, list splitting and the Gateway bridge remain
available.

## 2.0.0

**Breaking:** Discord bot lists, member searches and reacting users now emit
one item per entry by default. An empty page skips downstream actions. To
keep grouped pages and `nextBefore` or `nextAfter`, save `splitResults: false`
in the upgraded draft. Review item counts and mappings before publishing.
Split messages can include their own `_discord.messageUrl`. The bot rejects
oversized member searches, server pages and ban pages. Webhook receipts,
approval pass-through, signed waits and explicit legacy sends are unchanged.
Keep older versions active for pinned flows and pending runs.

## 1.1.1

Updated the Wormation Plugin SDK to 0.3.0 with the forms feature enabled.
The execution protocol, node settings and credential formats are unchanged.

## 1.1.0

Run `uv run gateway/pick.py --browser channel` from the source archive to
search Discord channels by server, category, name, type or ID. Copy the
selected ID into Wormation's existing text field. The browser runs locally
and requires a bot token. Existing v1.0.0 workflows can use the helper
without upgrading the installed plugin.

## 1.0.0

The Discord bot now supports 62 operations across 11 resources. Install
`discord-1.0.0.wormation-plugin` on Wormation 0.36.0 or later with protocol
0.3 enabled. The only approved API origin required by the plugin is
`https://discord.com`.

- Send embeds, small attachments, silent notifications and explicit user or
  role mentions through the bot or a webhook. Override webhook names and avatars.
- Edit and pin messages, manage reactions, publish announcements, send DMs
  and create polls. Customize the labels on signed response buttons.
- Manage roles, threads, forum posts, invites, emojis, channel permissions
  and scheduled events. Look up servers, members and bans.
- Split list results into workflow items and opt into operation metadata
  and message links.
- Use `gateway/pick.py` from the source distribution for interactive ID
  selection. The Wormation editor accepts manual IDs and expressions.
- Optionally run `gateway/bridge.py` from source with a separate Discord
  application for Gateway events, slash commands, button choices and forms.
  These start new webhook runs. Existing signed waits and approvals still use
  Wormation’s interaction endpoint.

**Upgrade:** keep older versions active until their pinned flows and outstanding
runs are retired. Approve only the required credentials and grants, rebind a
draft, run the disposable webhook smoke test and publish the draft separately.
From 0.1.0, recreate the bot credential using the raw token. The approval
credential still uses the full `Bot <token>` header. Automatic retries remain
disabled. Check delivery before retrying an uncertain write.
