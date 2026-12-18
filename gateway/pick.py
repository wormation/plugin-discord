# /// script
# requires-python = ">=3.11"
# dependencies = ["discord.py==2.7.1"]
# ///
"""Select Discord IDs interactively; only the selected IDs go to stdout."""

import argparse
import asyncio
import getpass
import json
import os
import sys

import discord


def choose(kind, objects):
    rows = sorted(objects, key=lambda x: (x.name.casefold(), x.id))
    if not rows:
        raise SystemExit(f"No accessible {kind} entries")
    for i, obj in enumerate(rows, 1):
        print(f"{i}. {ascii(obj.name)} ({obj.id})", file=sys.stderr)
    while True:
        print(f"Select {kind} [1–{len(rows)}]: ", end="", file=sys.stderr, flush=True)
        raw = input().strip()
        if raw.isdecimal() and 1 <= int(raw) <= len(rows):
            return rows[int(raw)-1]


async def pick(client, kinds):
    servers = [g async for g in client.fetch_guilds(limit=None)]
    server = choose("server", servers)
    ids = {"serverId": str(server.id), "guildId": str(server.id)}
    for kind in kinds:
        if kind == "channel":
            rows = await server.fetch_channels()
        elif kind == "role":
            rows = await server.fetch_roles()
        else:
            rows = [m async for m in server.fetch_members(limit=None)]
        key = "userId" if kind == "member" else f"{kind}Id"
        ids[key] = str(choose(kind, rows).id)
    return ids


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kinds", nargs="+", choices=["channel", "role", "member"])
    args = parser.parse_args()
    intents = discord.Intents.none()
    intents.members = "member" in args.kinds
    async with discord.Client(intents=intents) as client:
        await client.login(os.getenv("DISCORD_TOKEN") or getpass.getpass("Discord bot token: "))
        print(json.dumps(await pick(client, args.kinds)))


if __name__ == "__main__":
    asyncio.run(main())
