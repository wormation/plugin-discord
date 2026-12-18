# /// script
# requires-python = ">=3.11"
# dependencies = ["discord.py==2.7.1", "aiohttp>=3.12,<4"]
# ///
"""Optional single-server Discord Gateway → Wormation webhook adapter."""

import asyncio
import json
import logging
import os
from pathlib import Path
from urllib.parse import urlsplit

import aiohttp
import discord
from discord import app_commands


EVENTS = {"message", "reaction", "join", "leave", "roles", "channel", "command", "button", "form"}


def validate(config):
    for key in ("guild", "channels", "users", "events"):
        if not config.get(key):
            raise ValueError(f"Configure {key}")
    if not isinstance(config["events"], list) or set(config["events"]) - EVENTS:
        raise ValueError("Invalid events")
    for key in ("channels", "users"):
        if not isinstance(config[key], list):
            raise ValueError("Expected arrays of IDs")
    for value in [config["guild"], *config["channels"], *config["users"]]:
        if not isinstance(value, str) or not value.isascii() or not value.isdecimal() or int(value) <= 0:
            raise ValueError("Expected decimal string IDs")
    for key, limit in (("buttons", 80), ("fields", 45)):
        values = config.get(key, [])
        if (not isinstance(values, list) or len(values) > 5
                or any(not isinstance(v, str) or not v.strip() or len(v) > limit for v in values)
                or len(set(values)) != len(values)):
            raise ValueError(f"Invalid {key}")
    for action, key in (("button", "buttons"), ("form", "fields")):
        if action in config["events"] and not config.get(key):
            raise ValueError(f"Missing {key}")


class Bridge(discord.Client):
    def __init__(self, config, url, secret):
        validate(config)
        endpoint = urlsplit(url)
        if endpoint.scheme != "https" or not endpoint.hostname or endpoint.username or not secret:
            raise ValueError("Use a protected HTTPS webhook")
        self.config = config
        self.events = set(config["events"])
        intents = discord.Intents.none()
        intents.guilds = True
        intents.members = bool(self.events & {"join", "leave", "roles"})
        intents.guild_messages = intents.message_content = "message" in self.events
        intents.guild_reactions = "reaction" in self.events
        super().__init__(intents=intents)
        self.url = url
        self.secret = secret
        self.guild = discord.Object(id=int(config["guild"]))
        self.tree = app_commands.CommandTree(self)
        self.queue = asyncio.Queue(maxsize=256)
        self.sender = None

    def allowed(self, guild, channel=None, user=None):
        return (guild == self.guild.id
                and (channel is None or str(channel) in self.config["channels"])
                and (user is None or str(user) in self.config["users"]))

    async def setup_hook(self):
        if self.events & {"command", "button", "form"}:
            self.tree.command(name="wormation", description="Start a workflow", guild=self.guild)(self.command)
            existing = await self.tree.fetch_commands(guild=self.guild)
            if any(c.name != "wormation" or c.type != discord.AppCommandType.chat_input for c in existing):
                raise RuntimeError("Use a dedicated Discord application; refusing to replace other commands")
            await self.tree.sync(guild=self.guild)
        self.sender = asyncio.create_task(self.deliver())

    async def close(self):
        if self.sender:
            self.sender.cancel()
            await asyncio.gather(self.sender, return_exceptions=True)
        await super().close()

    def emit(self, event, guild, channel=None, **data):
        if event not in self.events or not self.allowed(guild, channel):
            return False
        try:
            self.queue.put_nowait(dict(event=event, guildId=str(guild),
                                       channelId=str(channel) if channel else None, **data))
        except asyncio.QueueFull:
            logging.error("Gateway queue full; event dropped")
            return False
        return True

    async def deliver(self):
        async with aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=15)) as session:
            while True:
                event = await self.queue.get()
                try:
                    async with session.post(self.url, json=event, allow_redirects=False,
                                            headers={"Authorization": f"Bearer {self.secret}"}) as reply:
                        if not 200 <= reply.status < 300:
                            logging.error("Webhook rejected %s (HTTP %d)", event["event"], reply.status)
                except (aiohttp.ClientError, TimeoutError):
                    logging.error("Webhook delivery uncertain for %s", event["event"])
                finally:
                    self.queue.task_done()

    async def on_message(self, message):
        if message.guild and not message.author.bot and not message.webhook_id:
            self.emit("message", message.guild.id, message.channel.id, messageId=str(message.id),
                      userId=str(message.author.id), content=message.content)

    async def on_raw_reaction_add(self, event):
        if event.user_id != self.user.id and not (event.member and event.member.bot):
            self.emit("reaction", event.guild_id, event.channel_id, messageId=str(event.message_id),
                      userId=str(event.user_id), emoji=str(event.emoji))

    async def on_member_join(self, member):
        self.emit("join", member.guild.id, userId=str(member.id))

    async def on_raw_member_remove(self, event):
        self.emit("leave", event.guild_id, userId=str(event.user.id))

    async def on_member_update(self, before, after):
        if before.roles != after.roles:
            self.emit("roles", after.guild.id, userId=str(after.id),
                      previous=[str(r.id) for r in before.roles], roles=[str(r.id) for r in after.roles])

    async def on_guild_channel_create(self, channel):
        self.emit("channel", channel.guild.id, createdChannelId=str(channel.id), name=channel.name)

    async def command(self, interaction: discord.Interaction, action: str,
                      channel: discord.TextChannel | None = None,
                      member: discord.Member | None = None, role: discord.Role | None = None):
        user = interaction.user.id
        if not self.allowed(interaction.guild_id, interaction.channel_id, user):
            await interaction.response.send_message("Not authorized.", ephemeral=True)
            return
        data = dict(userId=str(user), action=action, commandId=str(interaction.id))
        for key, obj in (("targetChannelId", channel), ("memberId", member), ("roleId", role)):
            if obj:
                data[key] = str(obj.id)

        async def submit(reply, event, **values):
            if (reply.user.id != user or reply.channel_id != interaction.channel_id
                    or not self.allowed(reply.guild_id, reply.channel_id, reply.user.id)):
                await reply.response.send_message("Not authorized.", ephemeral=True)
                return
            queued = self.emit(event, reply.guild_id, reply.channel_id, **data, **values)
            await reply.response.send_message("Queued." if queued else "Unavailable.", ephemeral=True)

        if action == "form" and "form" in self.events:
            modal = discord.ui.Modal(title="Wormation", timeout=300)
            for label in self.config["fields"]:
                modal.add_item(discord.ui.Label(text=label, component=discord.ui.TextInput(max_length=1000)))

            async def on_submit(reply):
                await submit(reply, "form", fields={item.text: item.component.value for item in modal.children})

            modal.on_submit = on_submit
            await interaction.response.send_modal(modal)
        elif action == "choose" and "button" in self.events:
            view = discord.ui.View(timeout=300)
            for label in self.config["buttons"]:
                button = discord.ui.Button(label=label)

                async def click(reply, choice=label):
                    if reply.user.id == user and not view.is_finished():
                        view.stop()
                        await submit(reply, "button", choice=choice)

                button.callback = click
                view.add_item(button)
            await interaction.response.send_message("Choose one:", view=view, ephemeral=True)
        else:
            await submit(interaction, "command")


if __name__ == "__main__":
    bridge = Bridge(json.loads(Path(os.environ["BRIDGE_CONFIG"]).read_text()),
                    os.environ["WORMATION_WEBHOOK"], os.environ["WORMATION_BEARER"])
    bridge.run(os.environ["DISCORD_TOKEN"])
