"""Verify the installed Discord plugin through the isolated mock worker."""
import argparse
import base64
from contextlib import contextmanager
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from unittest.mock import patch

import time
from datetime import datetime

ORIGIN = "https://discord.com"
TOKEN = "Bot fixture-Discord-sentinel"
SECRET = "fixture_hook_secret-123"
HOOK = ORIGIN + "/api/v10/webhooks/33/" + SECRET
SEND = dict(channelId="2", content="{{ $json.text }}")
WEBHOOK = dict(message="{{ $json.text }}")
ITEM = dict(channel="2", text="  Grüße 👋 @everyone  ")
MESSAGE = dict(id="3", channel_id="2", content="")


def clean(value):
    data = json.dumps(value)
    assert TOKEN[4:] not in data and SECRET not in data


@contextmanager
def diagnostics(api):
    """Capture child logs and raw OTLP span exports locally, without printing either."""
    collector = """
    const server = require('node:http2').createServer();
    server.on('stream', (stream, headers) => {
        stream.on('data', chunk => process.stderr.write(chunk));
        stream.on('end', () => {
            stream.respond({':status':200,'content-type':'application/grpc'}, {waitForTrailers:true});
            stream.on('wantTrailers', () => stream.sendTrailers({'grpc-status':'0'}));
            stream.end(Buffer.alloc(5));
        });
    });
    server.listen(0, '127.0.0.1', () => console.log(server.address().port));
    """
    with tempfile.TemporaryFile() as logs, tempfile.TemporaryFile() as spans, \
            subprocess.Popen(["node", "-e", collector], stdout=subprocess.PIPE, stderr=spans) as child:
        try:
            port = int(child.stdout.readline())

            @contextmanager
            def process(binary, env, cwd, *, log=None):
                # Keep diagnostics in our private capture for the secret checks below.
                env = dict(env, OTEL_EXPORTER_OTLP_ENDPOINT=f"http://127.0.0.1:{port}",
                           OTEL_BSP_SCHEDULE_DELAY="100")
                with subprocess.Popen([binary], env=env, cwd=cwd, stdout=logs, stderr=logs) as proc:
                    try:
                        yield proc
                    finally:
                        proc.terminate()
                        try:
                            proc.wait(timeout=10)
                        except subprocess.TimeoutExpired:
                            proc.kill()

            with patch.object(api.cutover, "process", process):
                yield
        finally:
            child.terminate()
        for stream in (logs, spans):
            stream.seek(0)
            data = stream.read()
            assert data and TOKEN[4:].encode() not in data and SECRET.encode() not in data
            if stream is spans:
                # Protocol 0.3 guests run under the worker's node span.
                assert b"wormation.node.kind" in data
                for kind in (b"discord.bot", b"discord.webhook", b"discord.approval_link", b"core.approval"):
                    assert kind in data, kind
        print("Logs and OTLP spans clean")


def smoke(kind, recipe):
    return {"format": 1, "variables": {}, "flows": [{
        "key": "ad4ca63c-03a6-42fb-8378-c4c16b226ea1", "name": "Discord · send webhook",
        "credentials": [{"type": recipe, "name": "Discord smoke webhook"}],
        "settings": {"tags": ["node-smoke-test"]},
        "definition": {"edges": [{"from": "start", "to": "send"}], "nodes": [
            {"id": "start", "type": "trigger.start", "position": {"x": 0, "y": 0}, "config": {}},
            {"id": "send", "type": kind, "position": {"x": 270, "y": 0},
             "config": dict(message="Hello from Wormation!", credential="rustmation:credential:0")}
        ]}}]}


def flow_step(call, kind, cfg):
    flow = call("FlowService/CreateFlow", name="Discord fixture")["flow"]
    start, = flow["nodes"]
    step = dict(id="step", type=kind, configJson=json.dumps(cfg))
    flow.update(nodes=[start, step], edges=[{"from": start["id"], "to": "step"}])
    return flow


def review_link(api, call, mock, kind, credential):
    config = dict(channelId=" 2\n", title="Review {{ $json.channel }}",
                  description="{{ $json.text }}", credential=credential)
    flow = flow_step(call, kind, config)
    review = dict(approverEmail=api.cutover.EMAIL, prompt="Review?", timeoutSeconds=60)
    flow["nodes"].append(dict(id="review", type="core.approval", configJson=json.dumps(review)))
    flow["edges"].append({"from": "step", "to": "review"})
    mock.calls.clear()
    items = [ITEM] + [dict(index=i) for i in range(16)]
    run = call("RunService/StartRun", flowId=flow["id"], draft=flow,
               inputJson=json.dumps(items))["runId"]
    def pending():
        return call("RunService/ListApprovals", runId=run).get("approvals")
    api.cutover.ready(pending)
    request, = pending()
    message, = mock.calls
    assert message[:2] == ("POST", "/api/v10/channels/2/messages")
    body = message[3]
    assert body["allowed_mentions"] == {"parse": []}
    assert body["embeds"] == [dict(title="Review 2", description=ITEM["text"], color=0x5865F2)]
    assert body["components"] == [dict(type=1, components=[
        dict(type=2, style=5, label="Review in Wormation", url=call.url + "/approvals?run=" + run)])]
    data = call("RunService/GetNodeData", runId=run, nodeId="step", side="DATA_SIDE_OUTPUT")
    assert json.loads(data["itemsJson"]) == items
    call("RunService/DecideApproval", approvalId=request["id"], decision="APPROVAL_DECISION_APPROVE")
    call("RunService/WatchRun", runId=run)
    assert call("RunService/GetRun", runId=run)["state"]["run"]["status"] == "succeeded"
    assert len(mock.calls) == 1
    mock.calls.clear()
    invalid = api.run(call, kind, dict(config, title=" "), [ITEM])
    assert invalid["status"] == "failed" and not mock.calls
    mock.replies = [(403, dict(message=SECRET))]
    denied = api.run(call, kind, config, [ITEM])
    clean(denied)
    assert denied["status"] == "failed" and len(mock.calls) == 1
    mock.calls.clear()
    print("Review link, built-in approval and resume passed", flush=True)


class Fixture:
    def __init__(self):
        self.calls = []
        self.mode = ""
        self.replies = []

    def __call__(self, method, path, headers, raw):
        assert headers["x-fixture-origin"] == ORIGIN
        if "/webhooks/" in path:
            assert path == f"/api/v10/webhooks/33/{SECRET}?wait=true"
            assert "Authorization" not in headers
            path = "webhook"
        else:
            assert headers["Authorization"] == TOKEN
        body = json.loads(raw) if raw else None
        self.calls.append((method, path, headers.get("X-Audit-Log-Reason"), body))
        if self.replies:
            return self.replies.pop(0)
        if self.mode == "lost":
            return None, None
        if self.mode == "rate":
            return 429, dict(code=99, retry_after=2, message=SECRET), {"Retry-After": "2"}
        if self.mode == "invalid":
            return 200, dict(id="invalid", url=HOOK)
        if self.mode == "revoked":
            return 404, dict(url=HOOK)
        if self.mode == "large":
            return 200, b"x"*(2*1024*1024+1)
        if path == "webhook":
            assert method == "POST" and body["allowed_mentions"] == {"parse": []}
            return 200, dict(MESSAGE, url=HOOK), {"X-Echo": SECRET}
        if path.startswith("/api/v10/channels/2/messages"):
            if method == "POST":
                return 200, MESSAGE
            if method == "GET":
                return 200, [MESSAGE] if "limit=" in path else MESSAGE
        if path == "/api/v10/channels/2" or path == "/api/v10/guilds/1/channels":
            return 200, [] if path.endswith("channels") and method == "GET" else {"id": "2"}
        if "/members?" in path:
            return 200, [{"user": {"id": "4"}}]
        if method == "PATCH":
            return 200, {"user": {"id": "4"}}
        return 204, b""


def operations():
    yield "send", SEND
    yield "reply", dict(SEND, replyId="7")
    for action in ("get", "delete", "react", "list"):
        yield "message."+action, dict(operation=action, channelId="2", messageId="3",
                                      emoji="{{ $json.emoji }}", limit=1, before="8", reason="Grüße!")
    for action in ("create", "get", "list", "update", "delete"):
        yield "channel."+action, dict(resource="channel", channelOperation=action,
                                      channelId="2", serverId="1", name="test", reason="audit!",
                                      clearTopic=True, detach=True)
    for action in ("list", "kick", "ban", "unban", "addRole", "removeRole", "timeout"):
        yield "member."+action, dict(resource="member", memberOperation=action, userId="4",
                                     roleId="5", serverId="1", limit=1, after="3", reason="ok")
    yield "clear", dict(resource="member", memberOperation="timeout", userId="4",
                        serverId="1", timeoutMode="clear")


def run_draft(call, flow, inputs, node):
    run = call("RunService/StartRun", flowId=flow["id"], draft=flow,
               inputJson=json.dumps(inputs))["runId"]
    call("RunService/WatchRun", runId=run)
    state = call("RunService/GetRun", runId=run)["state"]["run"]
    clean(state)
    assert state["status"] == "succeeded", state.get("error")
    data = call("RunService/GetNodeData", runId=run, nodeId=node, side="DATA_SIDE_OUTPUT")
    clean(data)
    return json.loads(data.get("itemsJson") or "[]")


def list_drafts(call, mock, account):
    """Reopen saved settings and follow the original input link."""
    kind, credential = account
    config = dict(operation="list", channelId="2", limit=2, before="{{ $json.before }}")
    first = [dict(MESSAGE, id="7"), dict(MESSAGE, id="6")]
    second = [dict(MESSAGE, id="5")]
    inputs = [dict(before=s) for s in ("9", "8", "6")]
    flow = flow_step(call, kind, dict(config, credential=credential))
    start, step = flow["nodes"]
    out = dict(id="out", type="core.set")
    flow["nodes"].append(out)
    flow["edges"].append({"from": "step", "to": "out"})

    def save(target, token, flag, grouped):
        cfg = dict(config, credential=token)
        if flag is not None:
            cfg["splitResults"] = flag
        step.update(type=target, configJson=json.dumps(cfg))
        assignments = [
            dict(name="result", value="{{ $json.nextBefore }}" if grouped else "{{ $json.id }}"),
            dict(name="input", value="{{ $('%s').linked().before }}" % start["id"])]
        out["configJson"] = json.dumps(dict(keepOnlySet=True, assignments=assignments))
        saved = call("FlowService/SaveFlow", flow=flow, expectedDraftVersion=flow["draftVersion"])["flow"]
        draft = call("FlowService/GetFlow", id=flow["id"])["flow"]
        assert saved["nodes"] == draft["nodes"]
        flow["draftVersion"] = draft["draftVersion"]
        node = next(n for n in draft["nodes"] if n["id"] == "step")
        assert node["type"] == target and json.loads(node["configJson"]) == cfg
        mock.calls.clear()
        mock.replies = [(200, rows) for rows in ([], first, second)]
        rows = run_draft(call, draft, inputs, "out")
        assert [c[:2] for c in mock.calls] == [
            ("GET", "/api/v10/channels/2/messages?limit=2&before=" + i["before"]) for i in inputs]
        expected = [(None, "9"), ("6", "8"), (None, "6")] if grouped else [
            ("7", "8"), ("6", "8"), ("5", "6")]
        assert rows == [dict(result=value, input=source) for value, source in expected], rows
        return draft

    save(kind, credential, False, True)
    save(kind, credential, True, False)
    draft = save(kind, credential, None, False)
    mock.calls.clear()
    mock.replies = [(200, [])]
    assert run_draft(call, draft, inputs[:1], "out") == [] and len(mock.calls) == 1
    print("Reopened split, grouped and omitted settings, cursors and linked inputs passed", flush=True)


def response_checks(api, call, mock, pairs):
    kind, credential = pairs["bot"]
    list_drafts(call, mock, pairs["bot"])

    def run(cfg, replies, expected, *, collect=False):
        mock.calls.clear()
        mock.replies = replies.copy()
        result = api.run(call, kind, dict(cfg, credential=credential), [ITEM]*len(replies), collect=collect)
        clean(result)
        assert result["status"] == "succeeded", result.get("error")
        assert json.loads(result.get("itemsJson") or "[]") == expected, result
        assert len(mock.calls) == len(replies) and not mock.replies
        return result

    messages = dict(operation="list", channelId="2", limit=2)
    run(messages, [(200, [])], [])
    page = [dict(MESSAGE, id="7"), dict(MESSAGE, id="6")]
    run(dict(messages, splitResults=False), [(200, page)], [dict(messages=page, nextBefore="6")])
    meta = dict(resource="message", operation="list", ids=dict(channelId="2", linkServerId="1"))
    run(dict(messages, includeMetadata=True, linkServerId="1"), [(200, page)],
        [dict(row, _discord=dict(meta, messageUrl="https://discord.com/channels/1/2/"+row["id"])) for row in page])
    users = [dict(id="4"), dict(id="5")]
    reactions = dict(operation="reactions", channelId="2", messageId="3", emoji="👍", limit=2)
    run(reactions, [(200, []), (200, users)], users)
    run(dict(reactions, splitResults=False), [(200, users)], [dict(users=users, nextAfter="5")])
    members = [dict(user=u) for u in users]
    search = dict(resource="member", memberOperation="search", serverId="1", queryText="a")
    run(search, [(200, []), (200, members)], members)
    mixed = run(messages, [(200, []), (200, [MESSAGE, None]), (403, dict(message=SECRET)), (200, page)],
                page, collect=True)
    assert len(mixed["failures"]) == 2
    assert all(f"item {i}:" in f["error"] for i, f in enumerate(mixed["failures"], 1))
    mock.calls.clear()
    invalid = api.run(call, kind, dict(SEND, credential=credential, splitResults="false"), [ITEM])
    assert invalid["status"] == "failed" and not mock.calls
    invalid = api.run(call, kind, dict(SEND, operation="wait", responderId="4", credential=credential), [ITEM]*2)
    assert invalid["status"] == "failed" and not mock.calls
    hook, token = pairs["webhook"]
    mock.replies = [(200, MESSAGE)]*15 + [(503, dict(message=SECRET))]
    result = api.run(call, hook, dict(WEBHOOK, credential=token), [dict(text=str(i)) for i in range(17)])
    assert result["status"] == "failed" and "item 15" in result["error"]
    assert [c[3]["content"] for c in mock.calls] == [str(i) for i in range(16)]
    mock.calls.clear()
    print("Discord pages, metadata, reactions, search, collection and webhook stop at index 15 passed", flush=True)


def operation_checks(api, call, mock, pairs):
    def run(which, config, *, name="", items=None, count=1, ok=True):
        kind, credential = pairs[which]
        mock.calls.clear()
        result = api.run(call, kind, dict(config, credential=credential), items or [ITEM])
        clean(result)
        assert result["status"] == ("succeeded" if ok else "failed"), (name, kind, result.get("error"))
        assert len(mock.calls) == count, (name, kind, len(mock.calls))
        rows = json.loads(result.get("itemsJson") or "[]")
        if name == "send":
            assert rows == [MESSAGE]
            assert mock.calls[0][3]["content"] == ITEM["text"]
        if name == "member.timeout":
            until = datetime.fromisoformat(mock.calls[0][3]["communication_disabled_until"])
            assert 45 < until.timestamp()-time.time() <= 61
        print(name or which, "passed", flush=True)
        return list(mock.calls), rows

    for name, cfg in operations():
        items = [dict(ITEM, emoji=e) for e in ("👍", "👩‍💻", "dev_ok:42")] if name == "message.react" else [ITEM]
        run("bot", cfg, name=name, items=items, count=len(items))
    run("bot", SEND, name="mixed", items=[ITEM, dict(text=False), ITEM], ok=False)
    kind, credential = pairs["bot"]
    mock.calls.clear()
    mixed = api.run(call, kind, dict(SEND, credential=credential), [ITEM, dict(text=False), ITEM], collect=True)
    clean(mixed)
    assert json.loads(mixed["itemsJson"]) == [MESSAGE, MESSAGE]
    assert len(mock.calls) == 2 and len(mixed["failures"]) == 1
    assert "item 1:" in mixed["failures"][0]["error"]
    calls, rows = run("webhook", WEBHOOK, items=[ITEM]*17, count=17)
    assert rows == [dict(channelId="2", messageId="3")]*17 and calls[0][3]["content"] == ITEM["text"]
    run("webhook", WEBHOOK, name="blank", items=[dict(text=" ")], count=0, ok=False)
    for mode in ("revoked", "invalid", "large", "lost", "rate"):
        mock.mode = mode
        for which, config in (("webhook", WEBHOOK), ("bot", SEND)):
            run(which, config, name=which+"."+mode, items=[ITEM, ITEM], ok=False)
    mock.mode = ""
    mock.calls.clear()


def check_next_version(call, bundle, activation, flow_id):
    """The shared fixture assumes v0.1.0; exercise pinning from the actual release."""
    data = json.loads(bundle.read_bytes())
    manifest = data["manifest"]
    base, patch = manifest["version"].rsplit(".", 1)
    manifest["version"] = f"{base}.{int(patch) + 1}"
    manifest.pop("signature", None)
    before = call("FlowService/GetFlow", id=flow_id)["flow"]
    second = call("PluginService/UploadPlugin", manifestJson=json.dumps(manifest),
                  component=data["component"])["plugin"]
    types = [r["id"] for r in second["credentialRequests"]]
    assert types and set(types).isdisjoint(activation["approvedTypes"])
    enabled = call("PluginService/SetPluginActivation", **dict(
        activation, version=second["version"], installation=second["installation"],
        approvedTypes=types, operations=[]))["plugin"]
    assert not any(op.get("approved") for op in enabled.get("operations", []))
    after = call("FlowService/GetFlow", id=flow_id)["flow"]
    assert before["nodes"] == after["nodes"] and before["draftVersion"] == after["draftVersion"]
    assert all(n["type"] not in second["kinds"] for n in after["nodes"])


def check(api, args):
    mock = Fixture()

    def credential(call, recipe, name, **fields):
        return call("CredentialService/CreateCredential", name=name, type=recipe,
                    fields=fields)["credential"]["id"]

    with api.tenant(mock) as call:
        if args.previous_bundle:
            try:
                api.install(call, args.previous_bundle)
            except RuntimeError as err:
                assert "retired" in str(err) or "no longer supported" in str(err), err
            else:
                raise AssertionError("A retired package was accepted")
        plugin = api.install(call, args.bundle, "wormation/plugin-discord" if args.marketplace else None)
        assert len(plugin["kinds"]) == 3 and not plugin.get("operations")
        kinds = {service: next(k for k in plugin["kinds"] if f".discord.{service}@" in k)
                 for service in ("bot", "webhook", "approval_link")}
        data = json.loads(args.bundle.read_bytes())
        digest = hashlib.sha256(base64.b64decode(data["component"])).hexdigest()
        assert all(k.endswith(f'@{plugin["version"]}:{digest}') for k in kinds.values())
        recipes = {name: next(r["id"] for r in plugin["credentialRequests"] if r["label"] == label)
                   for name, label in [("webhook", "Discord Webhook"), ("bot", "Discord Bot")]}
        assert len(set(recipes.values())) == len(plugin["credentialRequests"]) == 2
        print(kinds, recipes, hashlib.sha256(args.bundle.read_bytes()).hexdigest(), flush=True)
        activation = dict(package="discord", version=plugin["version"], installation=plugin["installation"],
                          enabled=True, hosts=["discord.com"], operations=[],
                          approvedTypes=list(recipes.values()), acknowledgeUnsigned=True)

        def activate(**updates):
            call("PluginService/SetPluginActivation", **dict(activation, **updates))

        activate(approvedTypes=[recipes["webhook"]], operations=[])
        hook = credential(call, recipes["webhook"], "Discord smoke webhook", url=HOOK)
        draft = smoke(kinds["webhook"], recipes["webhook"])
        if args.marketplace:
            assert draft == json.loads(Path("smoke.json").read_text())
        flow_id, = call("VersionService/ImportBundle", bundleJson=json.dumps(draft))["flowIds"]
        imported = call("FlowService/GetFlow", id=flow_id)["flow"]
        assert run_draft(call, imported, [{}], "send") == [dict(channelId="2", messageId="3")]
        assert len(mock.calls) == 1 and mock.calls[0][3]["content"] == "Hello from Wormation!"
        config = dict(WEBHOOK, credential=hook)
        assert api.run(call, kinds["webhook"], config, [ITEM])["status"] == "succeeded"
        mock.calls.clear()
        activate()
        pairs = {
            "bot": (kinds["bot"], credential(call, recipes["bot"], "Bot", token=TOKEN[4:])),
            "webhook": (kinds["webhook"], hook)}
        review_link(api, call, mock, kinds["approval_link"], pairs["bot"][1])
        operation_checks(api, call, mock, pairs)
        response_checks(api, call, mock, pairs)
        oversized = api.run(call, kinds["bot"], dict(SEND, credential=pairs["bot"][1]), [ITEM]*17)
        assert oversized["status"] == "failed" and not mock.calls

        def denied(kind, cfg):
            try:
                result = api.run(call, kind, cfg, [ITEM])
                clean(result)
                assert result["status"] == "failed"
            except RuntimeError as err:
                clean(str(err))
            assert not mock.calls

        for service, cfg in (("bot", SEND), ("webhook", WEBHOOK)):
            for other, accounts in pairs.items():
                if other != service:
                    denied(kinds[service], dict(cfg, credential=accounts[1]))
        result = api.resume_snapshot(call, kinds["webhook"], config, [ITEM],
                                     before_resume=lambda: activate(approvedTypes=[]))
        clean(result)
        assert result["status"] == "failed" and not mock.calls
        activate()
        exported = call("VersionService/ExportBundle", flowIds=[flow_id])["bundleJson"]
        clean(exported)
        assert hook not in exported and kinds["webhook"] in exported
        check_next_version(call, args.bundle, activation, flow_id)
        other = call("TeamService/CreateTenant", name="Second", slug="second")["tenantId"]
        call("TeamService/SwitchTenant", tenantId=other)
        assert not call("PluginService/ListPlugins").get("plugins")
        denied(kinds["webhook"], config)
        if args.export_smoke:
            args.export_smoke.write_text(json.dumps(draft, ensure_ascii=False, indent=2)+"\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wormation", type=Path, default=Path("../../wormation"))
    parser.add_argument("--bundle", type=Path, default=Path("target/discord-3.1.0.wormation-plugin"))
    parser.add_argument("--previous-bundle", type=Path, help="Verify rejection of a retired package")
    parser.add_argument("--export-smoke", type=Path)
    parser.add_argument("--marketplace", action="store_true")
    args = parser.parse_args()
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(args.wormation.resolve()/"crates/plugin-host/fixtures"))
    import integration
    with diagnostics(integration):
        check(integration, args)
