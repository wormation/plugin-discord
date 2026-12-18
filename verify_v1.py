"""Verify v1-only features with the core's isolated mock worker and a disposable tenant."""
import argparse
import json
import sys
from pathlib import Path

import parity


def verify(api, bundle):
    calls = []

    def respond(method, path, headers, raw):
        assert headers["x-fixture-origin"] == parity.ORIGIN
        if "/webhooks/" in path:
            assert "Authorization" not in headers and path.endswith("?wait=true")
            assert b'filename="hello.txt"' in raw and b"\r\n\r\nhello\r\n" in raw
            assert headers["Content-Type"].startswith("multipart/form-data;")
            assert b'"username":"Build"' in raw
            return 200, parity.MESSAGE
        assert headers["Authorization"] == parity.TOKEN
        body = json.loads(raw) if raw else {}
        calls.append((method, path, body))
        if path == "/api/v10/guilds/1/roles":
            return 200, [dict(id="4"), dict(id="5")]
        if path == "/api/v10/users/@me/channels":
            assert body == {"recipient_id": "4"}
            return 200, dict(id="2", type=1, recipients=[dict(id="4")])
        if path == "/api/v10/channels/2/messages/pins/3":
            assert method == "PUT"
            return 204, b""
        if path == "/api/v10/channels/2/threads":
            return 201, dict(id="6")
        assert path in ("/api/v10/channels/2/messages", "/api/v10/channels/2/messages/3")
        return 200, parity.MESSAGE

    with api.tenant(respond) as call:
        plugin = api.install(call, bundle, None)
        types = {r["label"]: r["id"] for r in plugin["credentialRequests"]}
        call("PluginService/SetPluginActivation", package="discord", version=plugin["version"],
             installation=plugin["installation"], enabled=True, hosts=["discord.com"],
             operations=[], approvedTypes=[types["Discord Bot"], types["Discord Webhook"]],
             acknowledgeUnsigned=True)

        def credential(label, **fields):
            return call("CredentialService/CreateCredential", name=label, type=types[label],
                        fields=fields)["credential"]["id"]

        accounts = dict(bot=credential("Discord Bot", token=parity.TOKEN[4:]),
                        webhook=credential("Discord Webhook", url=parity.HOOK))

        def run(service="bot", **config):
            kind = next(k for k in plugin["kinds"] if f".discord.{service}@" in k)
            result = api.run(call, kind, dict(config, credential=accounts[service]), [parity.ITEM])
            parity.clean(result)
            assert result["status"] == "succeeded", result.get("error")
            return json.loads(result["itemsJson"])

        rows = run(resource="role", guildId="1", splitResults=True)
        assert rows == [{"id": "4"}, {"id": "5"}]
        row, = run(operation="edit", channelId="2", messageId="3", embedTitle="{{ $json.text }}",
                   embedColor="57F287", includeMetadata=True, linkServerId="1")
        assert row["_discord"]["messageUrl"] == "https://discord.com/channels/1/2/3"
        method, _, body = calls[-1]
        assert method == "PATCH" and body["embeds"][0]["title"] == parity.ITEM["text"]
        assert body["allowed_mentions"]["parse"] == []
        run(operation="pin", channelId="2", messageId="3")
        run(operation="dm", userId="4", content="Hello", silent=True)
        assert calls[-1][2]["flags"] == 4096
        run(operation="poll", channelId="2", question="When?", answers="Now\nLater")
        assert calls[-1][2]["poll"]["duration"] == 24
        run(resource="forum", parentChannelId="2", forumContent="Hello",
            options='{"name":"Release","applied_tags":["7"]}')
        assert calls[-1][2]["message"]["allowed_mentions"] == {"parse": []}
        row, = run("webhook", username="Build", files='[{"name":"hello.txt","base64":"aGVsbG8="}]')
        assert row == {"channelId": "2", "messageId": "3"}
    print("Discord v1 installed-node checks passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wormation", type=Path, default=Path("../../wormation"))
    parser.add_argument("--bundle", type=Path, default=Path("target/discord-1.1.0.wormation-plugin"))
    args = parser.parse_args()
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(args.wormation.resolve() / "crates/plugin-host/fixtures"))
    import integration
    verify(integration, args.bundle)
