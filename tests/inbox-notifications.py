"""Run the built server against a private SQLite database and the log mailer."""
import base64
import concurrent.futures
import json
import os
from pathlib import Path
import socket
import sqlite3
import subprocess
import tempfile
import time
from contextlib import contextmanager

import requests

with socket.socket() as sock:
    sock.bind(("127.0.0.1", 0))
    host = f"127.0.0.1:{sock.getsockname()[1]}"
base = f"http://{host}"
secret = "whsec_" + base64.b64encode(b"x" * 32).decode()
hook = {"url": "https://hooks.invalid/private-path", "secret": secret}
admin = requests.Session()


@contextmanager
def server(folder, trusted=True):
    env = dict(os.environ, BIND=host, PUBLIC_URL=base, DATA_DIR=str(folder),
               DATABASE_URL=f"sqlite://{folder}/mail.db?mode=rwc", SESSION_SECRET="local-test-session",
               INBOUND_SECRET="test-relay", TRUST_INBOUND_AUTH_RESULTS="1" if trusted else "0", MAIL_DRIVER="log", AUTO_VERIFY_DOMAINS="1", SETUP_TOKEN="")
    env["RUST_LOG"] = "emailflare=debug,rmcp=trace,rmcp::service=trace"
    log = (folder / "diagnostics.log").open("w+")
    proc = subprocess.Popen(["target/debug/emailflare"], env=env, stdout=log, stderr=log)
    try:
        for _ in range(100):
            assert proc.poll() is None, "server exited"
            try:
                if requests.get(base + "/health", timeout=1).ok:
                    break
            except requests.ConnectionError:
                time.sleep(.05)
        else:
            raise AssertionError("startup timed out")
        yield
    finally:
        admin.close()  # Each new server reuses the port, never its predecessor’s sockets.
        proc.terminate()
        proc.wait(timeout=5)
        log.seek(0)
        captured = log.read()
        log.close()
        for marker in (secret, "private-path", "Private body", "owner@example.org", "eflive_"):
            assert marker not in captured, "private MCP data appeared in diagnostics"


def check(response, expected=200):
    assert response.status_code == expected, (response.status_code, response.text[:400])
    return response.json()


def key(user_id, **options):
    spec = dict(name="integration", type="live", scope="global", userId=user_id)
    return check(admin.post(base + "/api/keys", json={**spec, **options}), 201)


def account(name):
    return check(admin.post(base + "/api/admin/users", json={
        "name": name, "email": name + "@inbox.test", "userType": "member", "accessTypes": ["inbox"],
        "loginDisabled": True, "createInbox": True,
    }), 201)


def bearer(k):
    return {"Authorization": f"Bearer {k['key']}"}


def settings(user):
    return base + "/api/inbox/inboxes/" + user["inboxId"] + "/notifications"


def receive(to, mid, sender="owner@example.org", verdict="pass", extra=""):
    raw = (f"Authentication-Results: mx.relay.test; spf=pass; dmarc={verdict}\r\n"
           f"From: {sender}\r\nTo: {to}\r\nSubject: Confidential {mid}\r\n"
           f"Message-ID: <{mid}@example.org>\r\n{extra}\r\nPrivate body\r\n")
    return check(requests.post(base + "/api/inbound", data=raw.encode(),
                               headers={"X-Emailflare-Secret": "test-relay", "Content-Type": "message/rfc822"}))


def rpc(k, method, params, status=200, headers=None):
    res = requests.post(base + "/mcp", json={"jsonrpc": "2.0", "id": 1, "method": method, "params": params},
                        headers={"Accept": "application/json, text/event-stream", **bearer(k), **(headers or {})}, timeout=8)
    assert res.status_code == status, (method, res.status_code, res.text[:500])
    if status == 200:
        return res.json()


def call(k, name, args=None, denied=False):
    data = rpc(k, "tools/call", {"name": name, "arguments": args or {}})
    if denied:
        assert "error" in data or data["result"].get("isError"), (name, data)
        return
    assert "error" not in data and not data["result"].get("isError"), (name, data)
    return json.loads(data["result"]["content"][0]["text"])


def upgrade():
    with sqlite3.connect(":memory:") as db:
        db.execute("PRAGMA foreign_keys=ON")
        for script in sorted(Path("migrations").glob("000[1-7]_*.sql")):
            db.executescript(script.read_text())
        db.execute("""INSERT INTO inbox_emails VALUES
            ('e','p','t','one@example.org','Subject','html','plain','key','msg','parent','refs',
             'pass','pass','pass',1,'2026-01-02',0.7)""")
        db.execute("INSERT INTO attachments VALUES ('a','e','a.txt','text/plain','path',4,'2026-01-02')")
        original = db.execute("SELECT * FROM inbox_emails").fetchall()
        db.execute("INSERT INTO password_resets VALUES ('old','gone','later',0,'today')")
        db.execute("INSERT INTO inbox_members VALUES ('orphan','gone')")
        for script in sorted(Path("migrations").glob("*.sql")):
            if int(script.name.split("_")[0]) > 7:
                db.executescript(script.read_text())
        assert db.execute("PRAGMA integrity_check").fetchone() == ("ok",)
        assert not db.execute("SELECT 1 FROM inbox_members WHERE user_id='gone'").fetchone()
        assert not db.execute("SELECT 1 FROM password_resets WHERE user_id='gone'").fetchone()
        assert db.execute("SELECT * FROM inbox_emails").fetchall() == original
        assert db.execute("SELECT id FROM attachments WHERE email_id='e'").fetchall() == [("a",)]
        assert not db.execute("PRAGMA foreign_key_check").fetchall()
        print("PASS  upgrade preserves existing mail, authentication results and attachments")


def run(folder):
    with server(folder):
        check(admin.post(base + "/api/setup", json={
            "email": "admin@example.com", "name": "Admin", "password": "password123"}), 201)
        assert requests.get(base + "/docs").status_code == 401
        assert requests.get(base + "/docs/index.html").status_code == 404
        assert "EmailFlare RS" in admin.get(base + "/docs").text
        admin_id = check(admin.get(base + "/api/auth/me"))["id"]
        assert admin.post(base + "/api/domains", json={"name": "inbox.test"}).ok
        a, b = account("alice"), account("bob")
        ka, kb = key(a["id"]), key(b["id"])
        aid, bid = a["inboxId"], b["inboxId"]
        url = settings(a)
        assert check(requests.get(url, headers=bearer(ka)))["mode"] == "off"
        assert requests.get(url, headers=bearer(kb)).status_code == 403
        assert requests.patch(url, headers=bearer(kb), json={"mode": "off"}).status_code == 403

        for config in [{"mode": "all"}, {"mode": "bad"}, {"userId": b["id"]}, {"senders": ["*@example.org"]},
                       {**hook, "secret": "bad"}, {**hook, "url": "http://hooks.invalid/test"},
                       {**hook, "url": "https://127.0.0.1/secret"}, {**hook, "url": "https://user:pass@hooks.invalid/"}]:
            assert requests.patch(url, headers=bearer(ka), json=config).status_code in (400, 422), config

        init = rpc(ka, "initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                                      "clientInfo": {"name": "integration", "version": "1"}})
        assert init["result"]["serverInfo"]["name"] == "emailflare", init
        names = {t["name"] for t in rpc(ka, "tools/list", {})["result"]["tools"]}
        assert {"get_thread", "reply", "configure_notifications", "notification_history"} <= names
        assert not ({"execute", "request", "admin", "fetch"} & names)
        rpc(ka, "tools/list", {}, 403, {"Origin": "https://other.invalid"})
        rpc(key(None), "tools/list", {}, 401)
        test_key = key(a["id"], type="test")
        rpc(test_key, "tools/list", {}, 403)
        assert requests.patch(url, headers=bearer(test_key), json={"mode": "off"}).status_code == 403
        rpc(key(admin_id), "tools/list", {}, 403)
        rpc(key(a["id"], scope="domain"), "tools/list", {}, 403)
        assert admin.post(base + "/mcp", json={}).status_code == 401
        call(ka, "execute", {"code": "return 1"}, denied=True)
        call(ka, "get_notifications", {"inboxId": bid}, denied=True)
        call(ka, "configure_notifications", {"inboxId": aid, "changes": {"userId": b["id"]}}, denied=True)
        call(ka, "send", {"from": b["email"], "to": "test@example.org", "subject": "No", "text": "No"}, denied=True)
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            targets = [ka, kb] * 4
            seen = list(pool.map(lambda k: call(k, "list_inboxes")[0]["id"], targets))
            assert seen == [aid, bid] * 4, seen
        print("PASS  remote MCP handshake, credential checks and concurrent account isolation", flush=True)

        change = {"inboxId": aid, "changes": {**hook, "mode": "selected", "addSender": "Owner@Example.ORG"}}
        prefs = call(ka, "configure_notifications", change)
        assert prefs["senders"] == ["owner@example.org"] and prefs["origin"] == "https://hooks.invalid"
        assert "private-path" not in str(prefs) and secret not in str(prefs)
        assert check(admin.get(url))["mode"] == "off"
        # Two members of one address cannot change each other's preferences.
        assert admin.post(url.removesuffix("/notifications") + "/members", json={"userId": b["id"]}).ok
        assert check(requests.get(url, headers=bearer(kb)))["senders"] == []
        call(kb, "configure_notifications", {"inboxId": aid, "changes": {"addSender": "bob@example.org"}})
        assert check(requests.get(url, headers=bearer(ka)))["senders"] == ["owner@example.org"]
        assert admin.delete(url.removesuffix("/notifications") + "/members/" + b["id"]).ok
        assert check(requests.patch(settings(b), headers=bearer(kb), json={**hook, "mode": "all"}))["mode"] == "all"

        receive(a["email"], "no-match", "other@example.org")
        spoof = receive(a["email"], "spoof", verdict="fail", extra="Authentication-Results: other; dmarc=pass\r\n")
        receive(a["email"], "ambiguous", extra="From: second@example.org\r\n")
        assert check(requests.get(url + "/deliveries", headers=bearer(ka)))["data"] == []
        assert len(call(ka, "list_threads")["data"]) == 3
        first = receive(a["email"], "first")
        assert first == receive(a["email"], "first")
        other = receive(b["email"], "first", verdict="none")
        assert other["emailId"] != first["emailId"] and other["threadId"] != first["threadId"]
        ref = receive(b["email"], "other", extra="In-Reply-To: <spoof@example.org>\r\n")
        assert ref["threadId"] != spoof["threadId"]
        call(kb, "get_thread", {"threadId": first["threadId"]}, denied=True)
        thread = {"threadId": first["threadId"]}
        assert call(ka, "get_thread", thread)["thread"][0]["body_text"].strip() == "Private body"
        call(ka, "set_label", {**thread, "label": "review"})
        call(ka, "mark_read", {**thread, "read": True})
        call(ka, "set_thread_state", {**thread, "isStarred": True})
        second = receive(a["email"], "second", "other@example.org", extra="In-Reply-To: <first@example.org>\r\n")
        assert second["threadId"] == first["threadId"]
        reply = {**thread, "emailId": first["emailId"], "text": "Thanks", "idempotencyKey": "first-reply"}
        assert call(ka, "reply", reply)["threadId"] == first["threadId"]
        assert call(ka, "reply", reply)["cached"]
        call(ka, "reply", {**thread, "text": "Latest", "idempotencyKey": "next-reply"})
        sent = [m["to"] for m in call(ka, "get_thread", thread)["thread"] if m["direction"] == "outbound"]
        assert sent == ["owner@example.org", "other@example.org"], sent
        events = call(ka, "notification_history", {"inboxId": aid})["data"]
        assert len(events) == 1 and events[0]["emailId"] == first["emailId"]
        assert len(call(kb, "notification_history", {"inboxId": bid})["data"]) == 2
        event_id = events[0]["id"]
        with sqlite3.connect(folder / "mail.db") as db:
            body = db.execute("SELECT body FROM notification_deliveries WHERE id=?", (event_id,)).fetchone()[0]
            assert json.loads(body)["data"] == {"inboxId": aid, **thread, "emailId": first["emailId"]}
            assert "Private body" not in body and "Confidential" not in body and secret not in body
        print("PASS  exact and authenticated sender filters, duplicate handling, isolation and threaded reply", flush=True)

    # Simulate a process interruption and a failed destination. The reserved
    # .invalid hostname cannot deliver anything to an external receiver.
    with server(folder):
        with sqlite3.connect(folder / "mail.db") as db:
            db.execute("UPDATE notification_deliveries SET next_attempt=0 WHERE id=?", (event_id,))
            db.commit()
            for _ in range(90):
                row = db.execute("SELECT attempts,next_attempt,status,body FROM notification_deliveries WHERE id=?", (event_id,)).fetchone()
                if row[0] > 0 and row[1] > time.time() and row[1] < time.time() + 40:
                    break
                time.sleep(.2)
            assert row[0] and row[1] > time.time() and row[2:] == ("pending", body), row
            db.execute("UPDATE notification_deliveries SET status='failed' WHERE id=?", (event_id,))
        retry = call(ka, "retry_notification", {"inboxId": aid, "deliveryId": event_id})
        assert retry["id"] == event_id
        args = {"inboxId": aid, "changes": {"removeSender": "owner@example.org"}}
        assert call(ka, "configure_notifications", args)["senders"] == []
        assert call(ka, "notification_history", {"inboxId": aid})["data"][0]["status"] == "cancelled"
        receive(a["email"], "empty-list")
        assert len(call(ka, "notification_history", {"inboxId": aid})["data"]) == 1
        assert call(ka, "test_notifications", {"inboxId": aid})["status"] == "pending"
        call(ka, "configure_notifications", {"inboxId": aid, "changes": {"addSender": "owner@example.org"}})

    with server(folder, trusted=False):
        assert not check(requests.get(url, headers=bearer(ka)))["authenticatedInbound"]
        assert requests.patch(url, headers=bearer(ka), json={"mode": "selected"}).status_code == 400
        before = call(ka, "notification_history", {"inboxId": aid})["data"]
        receive(a["email"], "untrusted")
        after = call(ka, "notification_history", {"inboxId": aid})["data"]
        assert len(before) == len(after)
        assert admin.delete(url.removesuffix("/notifications") + "/members/" + a["id"]).ok
        assert requests.get(url, headers=bearer(ka)).status_code == 403
        with sqlite3.connect(folder / "mail.db") as db:
            assert db.execute("SELECT count(*) FROM notification_deliveries WHERE user_id=?", (a["id"],)).fetchone() == (0,)
        assert admin.delete(base + "/api/keys/" + kb["id"]).ok
        rpc(kb, "tools/list", {}, 401)
        print("PASS  durable retry, personal configuration, clear on membership removal, token revocation")


def offboard(folder):
    admin.cookies.clear()
    with server(folder):
        check(admin.post(base + "/api/setup", json={
            "email": "admin@example.com", "name": "Admin", "password": "password123"}), 201)
        assert admin.post(base + "/api/domains", json={"name": "inbox.test"}).ok
        delete = base + "/api/admin/users/"
        myself = check(admin.get(base + "/api/auth/me"))["id"]
        assert admin.delete(delete + myself).status_code == 400
        assert admin.delete(delete + "not-a-user").status_code == 404
        empty = account("empty")
        invite = check(admin.post(base + "/api/admin/invites", json={"email": empty["email"]}), 201)
        assert admin.delete(delete + empty["id"]).ok
        assert requests.get(base + "/api/invites/" + invite["token"]).status_code == 404
        assert not any(b["id"] == empty["inboxId"] for b in check(admin.get(base + "/api/inbox/inboxes")))
        retained, other = account("retained"), account("other")
        uid, bid = retained["id"], retained["inboxId"]
        secret_key = key(uid)
        shared_url = base + "/api/inbox/inboxes/" + other["inboxId"] + "/members"
        assert admin.post(shared_url, json={"userId": uid}).ok
        assert admin.post(shared_url, json={"userId": uid}).ok
        assert admin.post(base + "/api/inbox/inboxes/nonexistent/members", json={"userId": uid}).status_code == 404
        check(requests.patch(settings(retained), headers=bearer(secret_key), json={**hook, "mode": "all"}))
        received = receive(retained["email"], "retained")
        with sqlite3.connect(folder / "mail.db") as db:
            db.execute("PRAGMA foreign_keys=ON")
            db.execute("INSERT INTO password_resets VALUES ('reset',?,'later',0,'today')", (uid,))
            db.execute("INSERT INTO user_backup_codes VALUES ('backup',?,'hash',NULL,'today')", (uid,))
            db.execute("INSERT INTO push_subscriptions VALUES ('push',?,'url','key','auth','today')", (uid,))
            db.execute("INSERT INTO compose_idempotency VALUES (?,'token',200,'{}','today')", (uid,))
            db.execute("INSERT INTO api_key_domains SELECT ?,id FROM domains", (secret_key["id"],))
            db.execute("INSERT INTO scheduled_sends VALUES ('future',?,'{}',NULL,'2099','pending','today')",
                       (secret_key["id"],))
            db.execute("""CREATE TRIGGER fail_audit BEFORE INSERT ON audit_log WHEN NEW.action='user.delete'
                          BEGIN SELECT RAISE(ABORT, 'test rollback'); END""")
            db.commit()
            assert admin.delete(delete + uid).status_code == 500
            assert requests.get(settings(retained), headers=bearer(secret_key)).ok
            assert db.execute("SELECT count(*) FROM password_resets WHERE user_id=?", (uid,)).fetchone() == (1,)
            db.execute("DROP TRIGGER fail_audit")
            db.commit()
            assert admin.delete(delete + uid).ok
            assert db.execute("SELECT count(*) FROM audit_log WHERE target_id=? AND action='user.delete'", (uid,)).fetchone() == (1,)
            for table in ("password_resets", "user_backup_codes", "push_subscriptions", "compose_idempotency",
                          "inbox_members", "api_keys", "inbox_notifications", "notification_deliveries"):
                assert not db.execute(f"SELECT 1 FROM {table} WHERE user_id=?", (uid,)).fetchone(), table
            assert not db.execute("SELECT 1 FROM api_key_domains WHERE api_key_id=?", (secret_key["id"],)).fetchone()
            assert db.execute("SELECT status FROM scheduled_sends WHERE id='future'").fetchone() == ("cancelled",)
            assert db.execute("SELECT 1 FROM inbox_emails WHERE id=?", (received["emailId"],)).fetchone()
            assert db.execute("SELECT 1 FROM inboxes WHERE id=?", (bid,)).fetchone()
            assert not db.execute("PRAGMA foreign_key_check").fetchall()
        rpc(secret_key, "tools/list", {}, 401)
        assert [r["id"] for r in check(admin.get(shared_url))] == [other["id"]]
        replacement = {"name": "New owner", "email": retained["email"], "createInbox": True}
        check(admin.post(base + "/api/admin/users", json=replacement), 409)
        replacement["createInbox"] = False
        new_user = check(admin.post(base + "/api/admin/users", json=replacement), 201)
        assert call(key(new_user["id"]), "list_inboxes") == []
        assert admin.post(shared_url, json={"userId": new_user["id"]}).ok
        assert admin.delete(delete + other["id"]).ok
        assert [r["id"] for r in check(admin.get(shared_url))] == [new_user["id"]]
        check(admin.post(base + "/api/admin/users", json={
            "name": "Replacement", "email": other["email"], "createInbox": True}), 409)

        # An unused invitation issued by a removed administrator cannot grant access.
        grant = check(admin.post(base + "/api/admin/invites", json={
            "email": "temporary@inbox.test", "userType": "admin"}), 201)
        temporary = requests.Session()
        check(temporary.post(base + "/api/invites/" + grant["token"], json={
            "name": "Temporary", "password": "local-invite-test"}), 201)
        tid = check(temporary.get(base + "/api/auth/me"))["id"]
        pending = check(temporary.post(base + "/api/admin/invites", json={
            "email": "pending@inbox.test", "userType": "admin"}), 201)
        assert admin.delete(delete + tid).ok
        assert temporary.get(base + "/api/auth/me").status_code == 401
        check(requests.post(base + "/api/invites/" + pending["token"], json={
            "name": "Expired", "password": "local-invite-test"}), 404)
        print("PASS  credential cleanup, atomic rollback, mailbox retention and safe address reuse")


if __name__ == "__main__":
    upgrade()
    with tempfile.TemporaryDirectory() as tmp:
        run(Path(tmp))
    with tempfile.TemporaryDirectory() as tmp:
        offboard(Path(tmp))
