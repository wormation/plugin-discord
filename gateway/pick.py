# /// script
# requires-python = ">=3.11"
# dependencies = ["discord.py==2.7.1", "aiohttp>=3.9,<4"]
# ///
"""Select Discord IDs interactively; only the selected IDs go to stdout."""

import argparse
import asyncio
import getpass
import json
import os
from pathlib import Path
import secrets
import sys

import discord
from aiohttp import web


def channel_app(servers, prefix):
    app = web.Application()
    by_id = {str(g.id): g for g in sorted(servers, key=lambda g: (g.name.casefold(), g.id))}

    async def index(request):
        return web.Response(
            text=Path(__file__).with_name("channels.html").read_text(encoding="utf-8"),
            content_type="text/html",
            headers={
                "Cache-Control": "no-store",
                "Referrer-Policy": "no-referrer",
                "Content-Security-Policy": "default-src 'none'; script-src 'unsafe-inline'; "
                "style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'",
            },
        )

    async def options(request):
        key = request.match_info.get("server")
        if key is None:
            rows = {k: g.name for k, g in by_id.items()}
        else:
            if key not in by_id:
                raise web.HTTPNotFound()
            try:
                channels = await by_id[key].fetch_channels()
            except discord.HTTPException as exc:
                raise web.HTTPBadGateway() from exc
            categories = {c.id: c.name for c in channels if c.type == discord.ChannelType.category}
            rows = {}
            for c in sorted(channels, key=lambda c: (c.name.casefold(), c.id)):
                category = categories.get(c.category_id)
                parent = f"{category} / " if category else ""
                rows[str(c.id)] = f"{parent}{c.name} ({c.type})"
        return web.json_response(rows, headers={"Cache-Control": "no-store"})

    app.router.add_get(prefix, index)
    app.router.add_get(prefix + "servers", options)
    app.router.add_get(prefix + "channels/{server}", options)
    return app


async def browse(client):
    servers = [g async for g in client.fetch_guilds(limit=None)]
    prefix = f"/{secrets.token_urlsafe(24)}/"
    runner = web.AppRunner(channel_app(servers, prefix), access_log=None)
    await runner.setup()
    try:
        await web.TCPSite(runner, "127.0.0.1", 0).start()
        port = runner.addresses[0][1]
        print(f"Open http://127.0.0.1:{port}{prefix} locally. Press Ctrl+C to stop.", file=sys.stderr)
        await asyncio.Event().wait()
    finally:
        await runner.cleanup()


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
    parser.add_argument("--browser", action="store_true", help="Serve a local channel picker")
    parser.add_argument("kinds", nargs="+", choices=["channel", "role", "member"])
    args = parser.parse_args()
    if args.browser and args.kinds != ["channel"]:
        parser.error("--browser requires channel alone")
    intents = discord.Intents.none()
    intents.members = "member" in args.kinds
    async with discord.Client(intents=intents) as client:
        await client.login(os.getenv("DISCORD_TOKEN") or getpass.getpass("Discord bot token: "))
        if args.browser:
            await browse(client)
        else:
            print(json.dumps(await pick(client, args.kinds)))


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except KeyboardInterrupt:
        pass
