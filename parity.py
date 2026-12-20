"""Compare native and installed Discord operations through the isolated mock worker."""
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
NATIVE = {"bot":"integration.discord", "webhook":"integration.discordWebhook",
          "approval":"integration.discordApproval"}
SEND = dict(channelId="2", content="{{ $json.text }}")
LEGACY = dict(operation="send", channel="{{ $json.channel }}", body="{{ $json.payload }}",
              query=[dict(name="a", value="two words"), dict(name="a", value="{{ $json.text }}")])
WEBHOOK = dict(message="{{ $json.text }}")
APPROVAL = dict(channelId="2", approvalNodeId="review", message="{{ $json.text }}")
ITEM = dict(channel="2", text="  Grüße 👋 @everyone  ", payload=dict(content="Legacy!"))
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
                assert b"integration.operation" in data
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


def interaction(call, custom, text=None):
    data = dict(custom_id=custom, component_type=2)
    if text:
        data = dict(custom_id=custom, components=[dict(components=[
            dict(type=4, custom_id="answer", value=text)])])
    return call.interact(dict(type=5 if text else 3, application_id="1234", channel_id="2",
                              message=dict(id="3"), user=dict(id="4"), data=data))


def flow_step(call, kind, cfg, version=None, approval=False):
    flow = call("FlowService/CreateFlow", name="Discord fixture")["flow"]
    start, = flow["nodes"]
    step = dict(id="step", type=kind, configJson=json.dumps(cfg))
    if version:
        step["behaviorVersion"] = version
    flow.update(nodes=[start, step], edges=[{"from": start["id"], "to": "step"}])
    if approval:
        import cutover
        review = dict(approverEmail=cutover.EMAIL, prompt="Review?", timeoutSeconds=60)
        flow["nodes"].append(dict(id="review", type="core.approval", configJson=json.dumps(review)))
        flow["edges"].append({"from": "step", "to": "review"})
    return flow


def execute(api, call, kind, cfg, items, *, version=None, approval=False, callback=None):
    flow = flow_step(call, kind, cfg, version, approval)
    run = call("RunService/StartRun", flowId=flow["id"], draft=flow,
               inputJson=json.dumps(items))["runId"]
    if approval or callback:
        def parked():
            return call("RunService/GetRun", runId=run)["state"]["run"]["status"] in ("failed", "waiting")
        api.cutover.ready(parked)
        state = call("RunService/GetRun", runId=run)["state"]["run"]
        clean(state)
        assert state["status"] == "waiting", state.get("error")
        if approval:
            review, = call("RunService/ListApprovals", runId=run)["approvals"]
            call("RunService/DecideApproval", approvalId=review["id"], decision="APPROVAL_DECISION_APPROVE")
        else:
            callback()
    call("RunService/WatchRun", runId=run)
    result = call("RunService/GetNodeData", runId=run, nodeId="step", side="DATA_SIDE_OUTPUT")
    clean(result)
    return result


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
    yield "legacy", LEGACY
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


def list_drafts(api, call, mock, account, previous):
    """Reopen saved settings, follow the original input link and roll back a real draft."""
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

    def publish(draft, current):
        return call("VersionService/PublishFlow", flowId=draft["id"],
                    expectedDraftVersion=draft["draftVersion"], expectedPublishedVersion=current)["flow"]

    if previous:
        old = api.install(call, previous)
        assert old["version"] == "1.1.1"
        old_kind = next(k for k in old["kinds"] if ".discord.bot@" in k)
        recipe = next(r["id"] for r in old["credentialRequests"] if r["label"] == "Discord Bot")
        call("PluginService/SetPluginActivation", package="discord", version=old["version"],
             installation=old["installation"], enabled=True, hosts=["discord.com"],
             operations=[], approvedTypes=[recipe], acknowledgeUnsigned=True)
        token = call("CredentialService/CreateCredential", name="Previous bot", type=recipe,
                     fields=dict(token=TOKEN[4:]))["credential"]["id"]
        original = save(old_kind, token, None, True)
        version = publish(original, original.get("publishedVersion", "0"))["publishedVersion"]
        flow["publishedVersion"] = version
    save(kind, credential, False, True)
    save(kind, credential, True, False)
    draft = save(kind, credential, None, False)
    mock.calls.clear()
    mock.replies = [(200, [])]
    assert run_draft(call, draft, inputs[:1], "out") == [] and len(mock.calls) == 1
    if previous:
        assert draft["publishedVersion"] == version
        upgraded = publish(draft, version)
        restored = call("VersionService/RestoreVersion", flowId=flow["id"], version=version,
                        expectedDraftVersion=draft["draftVersion"])["flow"]
        assert restored["nodes"] == original["nodes"]
        publish(restored, upgraded["publishedVersion"])
        print("1.1.1 grouped default, draft upgrade, publication and rollback passed", flush=True)
    print("Reopened split, grouped and omitted settings, cursors and linked inputs passed", flush=True)


def response_checks(api, call, mock, pairs, previous):
    kind, credential = pairs["bot"][1]
    list_drafts(api, call, mock, pairs["bot"][1], previous)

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
    hook, token = pairs["webhook"][1]
    mock.replies = [(200, MESSAGE)]*15 + [(503, dict(message=SECRET))]
    result = execute(api, call, hook, dict(WEBHOOK, credential=token), [dict(text=str(i)) for i in range(17)])
    assert result["status"] == "failed" and "item 15" in result["error"]
    assert [c[3]["content"] for c in mock.calls] == [str(i) for i in range(16)]
    mock.calls.clear()
    print("Discord pages, metadata, reactions, search, collection and webhook stop at index 15 passed", flush=True)


def compare(api, call, mock, pairs):
    def run(which, config, *, name="", items=None, count=1, ok=True, callback=None):
        pair = []
        for index, (kind, credential) in enumerate(pairs[which]):
            mock.calls.clear()
            cfg = dict(config, credential=credential)
            if name == "legacy" and index:
                cfg["legacySend"] = True
            if name.endswith(".list") and index:
                cfg["splitResults"] = False  # Native bot v2 returns grouped pages.
            version = None if index or which != "bot" else (1 if name == "legacy" else 2)
            result = execute(api, call, kind, cfg, items or [ITEM], version=version,
                             approval=which == "approval", callback=callback)
            assert result["status"] == ("succeeded" if ok else "failed"), (name, kind, result.get("error"))
            assert len(mock.calls) == count, (name, kind, len(mock.calls))
            rows = json.loads(result.get("itemsJson") or "[]")
            if name == "legacy":
                assert rows[0]["body"] == MESSAGE and rows[0]["status"] == 200
                rows[0]["headers"].pop("date", None)
            if name == "send":
                assert rows == [MESSAGE]
            if name == "member.timeout":
                body = mock.calls[0][3]
                until = datetime.fromisoformat(body.pop("communication_disabled_until"))
                assert 45 < until.timestamp()-time.time() <= 61
            if callback or which == "approval":
                body = mock.calls[0][3]
                buttons = body["components"][0]["components"]
                if callback:
                    assert body.pop("enforce_nonce") and len(body.pop("nonce")) == 24
                    assert rows[0].pop("respondedAt") and rows[0]["status"] == "answered"
                    assert rows[0]["response"] == ("Hello!" if name == "text" else True)
                else:
                    assert body["content"] == ITEM["text"] and rows == items
                ids = [b.pop("custom_id").split(":") for b in buttons]
                assert len({tuple(parts[:3]) for parts in ids}) == 1
                assert ids[0][0] == ("wr1" if callback else "wa1")
                assert [v[-1] for v in ids] == {"choice":["yes","no"], "text":["open"],
                                               "approval":["a","r"]}[name]
            pair.append((list(mock.calls), rows))
        assert pair[0] == pair[1], name
        print(name or which, "passed", flush=True)
        return pair[0]

    for name, cfg in operations():
        items = [dict(ITEM, emoji=e) for e in ("👍", "👩‍💻", "dev_ok:42")] if name == "message.react" else [ITEM]
        run("bot", cfg, name=name, items=items, count=len(items))
    run("bot", SEND, name="mixed", items=[ITEM, dict(text=False), ITEM], ok=False)
    for index, (kind, credential) in enumerate(pairs["bot"]):
        mock.calls.clear()
        cfg = dict(SEND, credential=credential)

        def versioned(method, **params):
            if not index and method == "RunService/StartRun":
                params["draft"]["nodes"][-1]["behaviorVersion"] = 2
            return call(method, **params)

        mixed = api.run(versioned, kind, cfg, [ITEM, dict(text=False), ITEM], collect=True)
        clean(mixed)
        assert json.loads(mixed["itemsJson"]) == [MESSAGE, MESSAGE]
        assert len(mock.calls) == 2 and len(mixed["failures"]) == 1
        assert "item 1:" in mixed["failures"][0]["error"]
    for mode in ("choice", "text"):
        def callback():
            button = mock.calls[0][3]["components"][0]["components"][0]["custom_id"]
            reply = interaction(call, button)
            answer = None
            if mode == "text":
                assert reply["type"] == 9
                button, answer = reply["data"]["custom_id"], "Hello!"
                reply = interaction(call, button, answer)
            assert reply["data"]["content"] == "Response recorded."
            assert "unavailable" in interaction(call, button, answer)["data"]["content"]
        run("bot", dict(SEND, operation="wait", mode=mode, responderId="{{ $json.user }}"),
            name=mode, items=[dict(ITEM, user="4")], callback=callback)
    run("approval", APPROVAL, name="approval", items=[ITEM, dict(text="second")])
    calls, rows = run("webhook", WEBHOOK, items=[ITEM]*17, count=17)
    assert rows == [dict(channelId="2", messageId="3")]*17 and calls[0][3]["content"] == ITEM["text"]
    run("webhook", WEBHOOK, name="blank", items=[dict(text=" ")], count=0, ok=False)
    for mode in ("revoked", "invalid", "large", "lost", "rate"):
        mock.mode = mode
        for which, config in (("webhook", WEBHOOK), ("bot", SEND)):
            run(which, config, name=which+"."+mode, items=[ITEM, ITEM], ok=False)
    mock.mode = ""
    mock.calls.clear()


def migrate(api, call, pairs, activation):
    # This helper checks editor and MCP preview/apply, stale revisions, export,
    # rebinding, publication and native rollback for a config-preserving move.
    api.migration(call, pairs["webhook"], WEBHOOK, dict(activation, operations=[]))
    call("PluginService/SetPluginActivation", **activation)
    for service, cfg, version in (("bot", LEGACY, 1),
                                  ("bot", SEND, 2),
                                  ("bot", dict(SEND, operation="wait", responderId="4"), 2),
                                  ("approval", APPROVAL, 1)):
        (native, old), (target, new) = pairs[service]
        flow = flow_step(call, native, dict(cfg, credential=old), version, service == "approval")
        saved = call("FlowService/SaveFlow", flow=flow, expectedDraftVersion=flow["draftVersion"])["flow"]
        review = dict(flowId=saved["id"], nodeId="step", draftVersion=saved["draftVersion"],
                      credentialId=new)
        preview = call("FlowService/ReviewPluginReplacement", **review)
        assert preview["target"] == target and preview["behaviorVersion"] == version
        call("FlowService/ReviewPluginReplacement", review=preview["review"], **review)
        after = call("FlowService/GetFlow", id=saved["id"])["flow"]
        step = next(n for n in after["nodes"] if n["id"] == "step")
        expected = dict(cfg, credential=new)
        if service == "bot" and version == 1:
            expected["legacySend"] = True
        assert step["type"] == target and json.loads(step["configJson"]) == expected
        assert after["edges"] == saved["edges"]


def check(api, args):
    mock = Fixture()

    def credential(call, recipe, name, **fields):
        return call("CredentialService/CreateCredential", name=name, type=recipe,
                    fields=fields)["credential"]["id"]

    def native_bot(call):
        return credential(call, "httpHeader", "Native bot", origin=ORIGIN, header="Authorization", value=TOKEN)

    if args.migration:
        with api.tenant(mock) as call:
            rows = api.native_resume(call, NATIVE["webhook"], dict(WEBHOOK, credential=credential(
                call, "webhookUrl", "Hook", url=HOOK)), [ITEM])
            assert rows == [dict(channelId="2", messageId="3")]
            mock.calls.clear()

    with api.tenant(mock, discord_application="1234") as call:
        plugin = api.install(call, args.bundle, "wormation/plugin-discord" if args.marketplace else None)
        kinds = {service: next(k for k in plugin["kinds"] if f".discord.{service}@" in k)
                 for service in NATIVE}
        data = json.loads(args.bundle.read_bytes())
        digest = hashlib.sha256(base64.b64decode(data["component"])).hexdigest()
        assert all(k.endswith(f'@{plugin["version"]}:{digest}') for k in kinds.values())
        recipes = {name: next(r["id"] for r in plugin["credentialRequests"] if r["label"] == label)
                   for name, label in [("webhook", "Discord Webhook"), ("bot", "Discord Bot"),
                                       ("approval", "Discord Approval Bot")]}
        assert len(set(recipes.values())) == 3
        print(kinds, recipes, hashlib.sha256(args.bundle.read_bytes()).hexdigest(), flush=True)
        grants = [dict(op, approved=True) for op in plugin["operations"]]
        assert {(g["kind"], g["operation"]) for g in grants} == {
            (kinds["bot"], "signed-response"), (kinds["approval"], "approval")}
        activation = dict(package="discord", version=plugin["version"], installation=plugin["installation"],
                          enabled=True, hosts=["discord.com"], operations=grants,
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
        old = native_bot(call)
        pairs = {
            "bot": [(NATIVE["bot"], old), (kinds["bot"], credential(call, recipes["bot"], "Bot", token=TOKEN[4:]))],
            "approval": [(NATIVE["approval"], old), (kinds["approval"], credential(
                call, recipes["approval"], "Approval", value=TOKEN))],
            "webhook": [(NATIVE["webhook"], credential(call, "webhookUrl", "Native hook", url=HOOK)),
                        (kinds["webhook"], hook)]}
        compare(api, call, mock, pairs)
        response_checks(api, call, mock, pairs, args.previous_bundle)
        oversized = api.run(call, kinds["bot"], dict(SEND, credential=pairs["bot"][1][1]), [ITEM]*17)
        assert oversized["status"] == "failed" and not mock.calls

        def denied(kind, cfg):
            try:
                result = api.run(call, kind, cfg, [ITEM])
                clean(result)
                assert result["status"] == "failed"
            except RuntimeError as err:
                clean(str(err))
            assert not mock.calls

        for service, cfg in (("bot", SEND), ("webhook", WEBHOOK), ("approval", APPROVAL)):
            for other, accounts in pairs.items():
                if other != service:
                    denied(kinds[service], dict(cfg, credential=accounts[1][1]))
        result = api.resume_snapshot(call, kinds["webhook"], config, [ITEM],
                                     before_resume=lambda: activate(approvedTypes=[]))
        clean(result)
        assert result["status"] == "failed" and not mock.calls
        activate()
        if args.migration:
            migrate(api, call, pairs, activation)
            assert not mock.calls
        exported = call("VersionService/ExportBundle", flowIds=[flow_id])["bundleJson"]
        clean(exported)
        assert hook not in exported and kinds["webhook"] in exported
        api.check_second_version(call, args.bundle, dict(activation, operations=[]), flow_id)
        other = call("TeamService/CreateTenant", name="Second", slug="second")["tenantId"]
        call("TeamService/SwitchTenant", tenantId=other)
        assert not call("PluginService/ListPlugins").get("plugins")
        denied(kinds["webhook"], config)
        if args.export_smoke:
            args.export_smoke.write_text(json.dumps(draft, ensure_ascii=False, indent=2)+"\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wormation", type=Path, default=Path("../../wormation"))
    parser.add_argument("--bundle", type=Path, default=Path("target/discord-2.0.0.wormation-plugin"))
    parser.add_argument("--previous-bundle", type=Path, help="Also test upgrade and rollback from 1.1.1")
    parser.add_argument("--export-smoke", type=Path)
    parser.add_argument("--migration", action="store_true")
    parser.add_argument("--marketplace", action="store_true")
    args = parser.parse_args()
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(args.wormation.resolve()/"crates/plugin-host/fixtures"))
    import integration
    with diagnostics(integration):
        check(integration, args)
