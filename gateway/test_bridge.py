import unittest
from types import SimpleNamespace
from unittest.mock import AsyncMock, patch
from aiohttp.test_utils import TestClient, TestServer
from discord import ChannelType
from pick import channel_app, pick

from bridge import Bridge


CONFIG = dict(guild="1", channels=["2"], users=["3"], fields=["Reason", "Ticket"],
              buttons=["Stage", "Deploy", "Cancel"],
              events=["message", "roles", "button", "form", "command"])


def interaction(user=3):
    return SimpleNamespace(id=42, guild_id=1, channel_id=2, user=SimpleNamespace(id=user),
                           response=AsyncMock())


class BridgeTests(unittest.IsolatedAsyncioTestCase):
    async def test_channel_browser(self):
        category = SimpleNamespace(id=2, name="Support", type=ChannelType.category, category_id=None)
        channel = SimpleNamespace(id=1234567890123456789, name="general", type=ChannelType.text,
                                  category_id=2)
        guild = SimpleNamespace(id=1, name="Example", fetch_channels=AsyncMock(return_value=[channel, category]))
        async with TestClient(TestServer(channel_app([guild], "/private/"))) as client:
            self.assertEqual((await client.get("/servers")).status, 404)
            self.assertEqual(await (await client.get("/private/servers")).json(), {"1": "Example"})
            self.assertEqual((await client.get("/private/channels/3")).status, 404)
            guild.fetch_channels.assert_not_called()
            rows = await (await client.get("/private/channels/1")).json()
            self.assertEqual(rows["1234567890123456789"], "Support / general (text)")

    async def test_server_picker(self):
        async def items(*rows, limit=None):
            for row in rows:
                yield row

        obj = SimpleNamespace(id=4, name="Support")
        guild = SimpleNamespace(id=1, name="Example", fetch_channels=AsyncMock(return_value=[obj]),
                                fetch_roles=AsyncMock(return_value=[obj]), fetch_members=lambda **kw: items(obj))
        client = SimpleNamespace(fetch_guilds=lambda **kw: items(guild))
        with patch("builtins.input", return_value="1"), patch("builtins.print"):
            ids = await pick(client, ["channel", "member", "role"])
        self.assertEqual(ids, dict(serverId="1", guildId="1", channelId="4", userId="4", roleId="4"))

    def setUp(self):
        self.bridge = Bridge(CONFIG, "https://example.org/hook", "fixture")

    async def test_event_scope(self):
        self.assertFalse(self.bridge.emit("message", 2, 2))
        self.assertFalse(self.bridge.emit("message", 1, 4))
        self.assertFalse(self.bridge.emit("leave", 1))
        self.assertTrue(self.bridge.emit("roles", 1))
        self.assertEqual(self.bridge.queue.get_nowait()["guildId"], "1")
        for author in [True, False]:
            await self.bridge.on_message(SimpleNamespace(guild=SimpleNamespace(id=1),
                author=SimpleNamespace(bot=author, id=6), channel=SimpleNamespace(id=2),
                webhook_id=None, id=8, content="hello"))
        self.assertEqual(self.bridge.queue.qsize(), 1)

    async def test_command_and_button(self):
        await self.bridge.command(interaction(99), "deploy")
        self.assertTrue(self.bridge.queue.empty())
        await self.bridge.command(interaction(), "deploy", role=SimpleNamespace(id=4))
        self.assertEqual(self.bridge.queue.get_nowait()["roleId"], "4")
        request = interaction()
        await self.bridge.command(request, "choose")
        view = request.response.send_message.await_args.kwargs["view"]
        await view.children[1].callback(interaction())
        await view.children[0].callback(interaction())
        self.assertEqual(self.bridge.queue.get_nowait()["choice"], "Deploy")
        self.assertTrue(self.bridge.queue.empty())

    async def test_modal(self):
        request = interaction()
        await self.bridge.command(request, "form")
        modal = request.response.send_modal.await_args.args[0]
        await modal.on_submit(interaction(99))
        self.assertTrue(self.bridge.queue.empty())
        await modal.on_submit(interaction())
        self.assertEqual(list(self.bridge.queue.get_nowait()["fields"]), CONFIG["fields"])

    def test_require_protected_configuration(self):
        with self.assertRaises(ValueError):
            Bridge(CONFIG, "http://example.org", "fixture")
        with self.assertRaises(ValueError):
            Bridge(dict(CONFIG, users=[]), "https://example.org", "fixture")
