import base64
import hashlib
import hmac
import json
import os
import re
import sqlite3
import struct
import threading
import time
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, HTTPServer

import requests

BASE = os.environ.get("BASE_URL", "http://127.0.0.1:8788")
WS_BASE = BASE.replace("https://", "wss://").replace("http://", "ws://")
DB = os.environ.get("E2E_DB", "data/emailflare.db")
DATA_DIR = os.environ.get("E2E_DATA_DIR", os.path.dirname(os.path.abspath(DB)))
HOOK_PORT = 8799

results = []
print(f"base url: {BASE}")


def check(name, cond, detail=""):
    results.append((name, bool(cond), detail))
    print(("PASS  " if cond else "FAIL  ") + name + ("" if cond else f"  <-- {detail}"))


def db():
    conn = sqlite3.connect(DB)
    conn.row_factory = sqlite3.Row
    return conn


def scalar(sql, params=()):
    conn = db()
    try:
        row = conn.execute(sql, params).fetchone()
        return row[0] if row else None
    finally:
        conn.close()


def totp(secret):
    alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"
    bits = value = 0
    out = bytearray()
    for ch in secret.rstrip("=").upper():
        value = (value << 5) | alphabet.index(ch)
        bits += 5
        if bits >= 8:
            out.append((value >> (bits - 8)) & 0xFF)
            bits -= 8
    counter = int(time.time()) // 30
    digest = hmac.new(bytes(out), struct.pack(">Q", counter), hashlib.sha1).digest()
    offset = digest[-1] & 0x0F
    return str((struct.unpack(">I", digest[offset:offset + 4])[0] & 0x7FFFFFFF) % 1_000_000).zfill(6)


# ── Webhook receiver ─────────────────────────────────────────────────────────

received_hooks = []


class HookHandler(BaseHTTPRequestHandler):
    def do_POST(self):
        length = int(self.headers.get("content-length", 0))
        body = self.rfile.read(length)
        received_hooks.append((dict(self.headers), body))
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"ok")

    def log_message(self, *args):
        pass


hook_server = HTTPServer(("127.0.0.1", HOOK_PORT), HookHandler)
threading.Thread(target=hook_server.serve_forever, daemon=True).start()

class ApiSession(requests.Session):
    def request(self, method, url, *args, **kwargs):
        if url.startswith("/"):
            url = BASE + url
        return super().request(method, url, *args, **kwargs)


admin = ApiSession()
member = ApiSession()
fresh = ApiSession()


def api(session, method, path, **kwargs):
    kwargs.setdefault("timeout", 20)
    return session.request(method, BASE + path, **kwargs)


print("── health / setup / auth ──────────────────────────────────────────")
r = requests.get(BASE + "/health", timeout=10)
check("health endpoint", r.status_code == 200 and r.json().get("ok") is True, r.text)
r = admin.get(BASE + "/api/setup/status")
check("setup reports uninitialized", r.status_code == 200 and r.json()["initialized"] is False, r.text)
r = admin.post(BASE + "/api/setup", json={"name": "Admin", "email": "admin@example.com", "password": "password123"})
check("setup creates admin + session", r.status_code == 201 and "ef_session" in admin.cookies, r.text)
me = admin.get(BASE + "/api/auth/me")
check("me returns admin", me.status_code == 200 and me.json()["user_type"] == "admin", me.text)
admin_id = me.json()["id"]
r = admin.post(BASE + "/api/auth/logout")
check("logout", r.status_code == 200 and admin.get(BASE + "/api/auth/me").status_code == 401)
r = admin.post(BASE + "/api/auth/login", json={"email": "admin@example.com", "password": "wrong"})
check("bad password rejected", r.status_code == 401, r.text)
r = admin.post(BASE + "/api/auth/login", json={"email": "admin@example.com", "password": "password123"})
check("login works", r.status_code == 200, r.text)
r = admin.post(BASE + "/api/auth/change-password", json={"currentPassword": "nope", "newPassword": "password123"})
check("change-password rejects wrong current", r.status_code == 400, r.text)

print("── domains / keys ─────────────────────────────────────────────────")
r = admin.post(BASE + "/api/domains", json={"name": "mail.example.com"})
check("create domain", r.status_code in (200, 201), r.text)
domains = admin.get(BASE + "/api/domains").json()
domain1 = next(d for d in domains if d["name"] == "mail.example.com")
check("domain listed + auto verified", domain1["verified"] in (1, True), domain1)
r = admin.post(BASE + "/api/domains", json={"name": "other.example.com"})
check("create second domain", r.status_code in (200, 201), r.text)
other = next(d for d in admin.get(BASE + "/api/domains").json() if d["name"] == "other.example.com")
check("domain detail", admin.get(f"/api/domains/{domain1['id']}").status_code == 200)
check("domain dns", admin.get(f"/api/domains/{domain1['id']}/dns").status_code == 200)
check("domain verify endpoint", admin.post(f"/api/domains/{domain1['id']}/verify").status_code == 200)
check("domain catalog", admin.get("/api/domains/catalog").status_code == 200)
r = admin.post(BASE + "/api/domains", json={"name": "not-an-email"})
check("invalid domain rejected", r.status_code == 400, r.text)

r = admin.post(BASE + "/api/keys", json={"name": "Live key", "type": "live", "scope": "global"})
check("create live key", r.status_code in (200, 201) and r.json()["key"].startswith("eflive_"), r.text)
live_key = r.json()["key"]
r = admin.post(BASE + "/api/keys", json={"name": "Test key", "type": "test", "scope": "global"})
check("create test key", r.status_code in (200, 201) and r.json()["key"].startswith("eftest_"), r.text)
test_key = r.json()["key"]
r = admin.post(BASE + "/api/keys", json={"name": "Scoped key", "type": "live", "scope": "domain", "domainIds": [domain1["id"]]})
check("create domain-scoped key", r.status_code in (200, 201), r.text)
scoped_key = r.json()["key"]
r = admin.post(BASE + "/api/keys", json={"name": "Throwaway", "type": "live", "scope": "global"})
throwaway_id, throwaway_key = r.json()["id"], r.json()["key"]
r = admin.delete(f"/api/keys/{throwaway_id}")
check("revoke key", r.status_code == 200, r.text)
r = requests.post(BASE + "/v1/send", json={"from": "hello@mail.example.com", "to": "x@example.com", "subject": "x", "text": "x"},
                  headers={"Authorization": f"Bearer {throwaway_key}"})
check("revoked key rejected", r.status_code == 401, r.text)
r = requests.post(BASE + "/v1/send", json={"from": "hello@mail.example.com", "to": "x@example.com", "subject": "x", "text": "x"},
                  headers={"Authorization": "Bearer eflive_bogus"})
check("invalid key rejected", r.status_code == 401, r.text)

print("── templates ──────────────────────────────────────────────────────")
r = admin.get(BASE + "/api/templates")
check("seeded templates present", r.status_code == 200 and len(r.json()) >= 12, len(r.json()))
check("template themes", admin.get("/api/templates/themes").status_code == 200)
r = admin.post(BASE + "/api/templates", json={
    "name": "E2E Template", "slug": "e2e-template", "subject": "Hello {{name}}",
    "htmlBody": '<p>Hi {{name}}</p><a href="https://example.com/landing">Go</a>',
    "textBody": "Hi {{name}}",
})
check("create template", r.status_code in (200, 201), r.text)
check("template by slug", admin.get("/api/templates/e2e-template").status_code == 200)
r = admin.put(BASE + "/api/templates/e2e-template", json={
    "name": "E2E Template", "slug": "e2e-template", "subject": "Hello {{name}}!",
    "htmlBody": '<p>Hi {{name}}</p><a href="https://example.com/landing">Go</a>',
})
check("update template", r.status_code == 200, r.text)
r = admin.post("/api/templates/e2e-template/preview", json={"variables": {"name": "Casey"}})
check("preview renders variables", r.status_code == 200 and "Casey" in json.dumps(r.json()), r.text)

print("── sending ────────────────────────────────────────────────────────")
def send(payload, key=live_key, headers=None):
    h = {"Authorization": f"Bearer {key}"}
    if headers:
        h.update(headers)
    return requests.post(BASE + "/v1/send", json=payload, headers=h, timeout=20)

r = send({"from": "hello@mail.example.com", "fromName": "Hello", "to": "casey@example.com",
          "subject": "E2E plain", "html": "<p>plain</p>", "text": "plain", "replyTo": "reply@mail.example.com"})
check("plain send", r.status_code == 200 and r.json()["results"][0].get("cfId"), r.text)
r = send({"from": "hello@mail.example.com", "to": "casey@example.com", "subject": "E2E template",
          "templateSlug": "e2e-template", "variables": {"name": "Casey"}})
check("template send", r.status_code == 200, r.text)
r = send({"from": "hello@mail.example.com", "to": ["a@example.com", "b@example.com"], "subject": "E2E multi", "text": "multi"})
check("multiple recipients", r.status_code == 200 and len(r.json()["results"]) == 2, r.text)
r1 = send({"from": "hello@mail.example.com", "to": "idem@example.com", "subject": "E2E idem", "text": "once"},
          headers={"Idempotency-Key": "e2e-idem-1"})
r2 = send({"from": "hello@mail.example.com", "to": "idem@example.com", "subject": "E2E idem", "text": "once"},
          headers={"Idempotency-Key": "e2e-idem-1"})
check("idempotent replay", r1.status_code == 200 and r2.json().get("cached") is True
      and r1.json()["results"][0]["cfId"] == r2.json()["results"][0]["cfId"], r2.text)
r = send({"from": "hello@mail.example.com", "to": "casey@example.com", "subject": "E2E test capture",
          "html": '<p>Hi Casey</p><a href="https://example.com/landing">Go</a>', "templateSlug": "e2e-template",
          "variables": {"name": "Casey"}, "track": True}, key=test_key)
check("test-key send accepted", r.status_code == 200, r.text)
tests = admin.get("/api/test-emails").json()
tests = tests["data"] if isinstance(tests, dict) else tests
test_row = next((t for t in tests if t["subject"] == "E2E test capture"), None)
check("test-key email captured", test_row is not None, tests[:2])
check("test-key renders template variables", test_row is not None and "Hi Casey" in (test_row.get("html_body") or ""), test_row)
pixel = re.search(r"/v1/t/o/([A-Za-z0-9_-]+)", (test_row or {}).get("html_body") or "")
check("tracking pixel injected", pixel is not None)
click = re.search(r"/v1/t/c/([A-Za-z0-9_-]+)\?url=([^\"']+)", (test_row or {}).get("html_body") or "")
if pixel:
    r = requests.get(BASE + pixel.group(0), timeout=10)
    check("open pixel returns gif", r.status_code == 200 and r.headers.get("content-type", "").startswith("image/gif"), r.headers)
if click:
    r = requests.get(BASE + click.group(0), allow_redirects=False, timeout=10)
    check("click redirect", r.status_code == 302 and r.headers.get("location") == "https://example.com/landing", r.headers)
r = requests.get(BASE + "/v1/t/c/not-a-real-token?url=https://evil.example/phish", allow_redirects=False, timeout=10)
check("unissued click link refused", r.status_code == 400, r.status_code)
r = send({"from": "hello@mail.example.com", "to": "casey@example.com", "subject": "E2E click", "html": "<p>no link</p>"})
check("send without link", r.status_code == 200, r.text)
# suppression
admin.post("/api/suppressions", json={"email": "blocked@example.com", "reason": "manual"})
r = send({"from": "hello@mail.example.com", "to": "blocked@example.com", "subject": "E2E blocked", "text": "no"})
check("suppressed recipient refused", r.status_code == 502 and "Suppressed" in r.text, r.text)
admin.delete(f"/api/suppressions/{scalar('SELECT id FROM suppressions WHERE email=?', ('blocked@example.com',))}")
# list + unsubscribe
r = admin.post("/api/lists", json={"name": "E2E List", "slug": "e2e-list"})
check("create list", r.status_code in (200, 201), r.text)
list_id = r.json()["id"]
r = send({"from": "hello@mail.example.com", "to": "unsub@example.com", "subject": "E2E unsub",
          "text": "unsubscribe", "listId": list_id})
check("list send", r.status_code == 200, r.text)
token = scalar("SELECT token FROM unsubscribe_tokens WHERE email=? ORDER BY created_at DESC LIMIT 1", ("unsub@example.com",))
check("unsubscribe token created", token is not None)
if token:
    r = requests.get(BASE + f"/v1/unsubscribe?token={token}", timeout=10)
    check("unsubscribe page", r.status_code == 200 and "unsubscribed" in r.text.lower(), r.text[:120])
    check("unsubscribe adds suppression", scalar("SELECT reason FROM suppressions WHERE email=?", ("unsub@example.com",)) == "unsubscribed")
send({"from": "hello@mail.example.com", "to": "unsub2@example.com", "subject": "E2E unsub post",
      "text": "unsubscribe", "listId": list_id})
token2 = scalar("SELECT token FROM unsubscribe_tokens WHERE email=? ORDER BY created_at DESC LIMIT 1", ("unsub2@example.com",))
r = requests.post(BASE + f"/v1/unsubscribe?token={token2}", timeout=10)
check("unsubscribe POST endpoint", r.status_code == 200 and r.json().get("ok") is True, r.text)
# domain scope
r = send({"from": "hello@mail.example.com", "to": "scope@example.com", "subject": "E2E scope ok", "text": "ok"}, key=scoped_key)
check("scoped key allows its domain", r.status_code == 200, r.text)
r = send({"from": "hello@other.example.com", "to": "scope@example.com", "subject": "E2E scope bad", "text": "no"}, key=scoped_key)
check("scoped key blocks other domain", r.status_code == 403, r.text)
# scheduled
when = (datetime.now(timezone.utc) + timedelta(seconds=9)).isoformat()
r = send({"from": "hello@mail.example.com", "to": "later@example.com", "subject": "E2E scheduled", "text": "later", "sendAt": when})
check("scheduled send accepted", r.status_code == 202 and r.json().get("scheduled") is True, r.text)

print("── logs / stats / test mailbox ────────────────────────────────────")
r = admin.get("/api/logs?limit=5")
check("logs list", r.status_code == 200 and len(r.json()["data"]) >= 5, r.text[:120])
log_id = r.json()["data"][0]["id"]
check("log detail", admin.get(f"/api/logs/{log_id}").status_code == 200)
r = admin.get("/api/logs?status=sent&limit=3")
check("logs status filter", r.status_code == 200 and all(x["status"] == "sent" for x in r.json()["data"]), r.text[:120])
r = admin.get("/api/logs?search=E2E%20plain")
check("logs search", r.status_code == 200 and r.json()["total"] >= 1, r.text[:120])
check("delete template by slug", admin.delete("/api/templates/e2e-template").status_code == 200)
r = admin.get("/api/stats?range=7d")
check("stats", r.status_code == 200 and "totalEmails" in r.json(), r.text[:120])
check("test-email detail", admin.get(f"/api/test-emails/{test_row['id']}").status_code == 200)
check("delete test email", admin.delete(f"/api/test-emails/{test_row['id']}").status_code == 200)
check("test-emails clear", admin.delete("/api/test-emails").status_code == 200)

print("── inbox / inbound ────────────────────────────────────────────────")
r = admin.post("/api/inbox/inboxes", json={"email": "support@mail.example.com", "displayName": "Support"})
check("create inbox", r.status_code in (200, 201), r.text)
inbox_id = r.json().get("id") or scalar("SELECT id FROM inboxes WHERE email=?", ("support@mail.example.com",))
r = admin.post("/api/inbox/inboxes", json={"email": "support@mail.example.com"})
check("duplicate inbox rejected", r.status_code == 409, r.text)
check("inboxes list", any(i["email"] == "support@mail.example.com" for i in admin.get("/api/inbox/inboxes").json()))
check("inbox update", admin.put(f"/api/inbox/inboxes/{inbox_id}", json={"displayName": "Support Team", "mode": "thread"}).status_code == 200)
check("inbox routing", admin.post(f"/api/inbox/inboxes/{inbox_id}/routing", json={"mode": "thread"}).status_code in (200, 204), "routing")
check("inbox member add", admin.post(f"/api/inbox/inboxes/{inbox_id}/members", json={"userId": admin_id}).status_code in (200, 201))
check("inbox members list", any(m["id"] == admin_id for m in admin.get(f"/api/inbox/inboxes/{inbox_id}/members").json()))
check("second inbox", admin.post("/api/inbox/inboxes", json={"email": "sales@mail.example.com"}).status_code in (200, 201))

def inbound(raw, content_type="message/rfc822", headers=None):
    merged = {"content-type": content_type}
    if headers:
        merged.update(headers)
    return requests.post(BASE + "/api/inbound", data=raw.encode(), headers=merged, timeout=20)

raw1 = "\r\n".join([
    "From: Alice <alice@example.com>", "To: support@mail.example.com", "Subject: E2E question",
    "Message-ID: <e2e-1@example.com>", "Date: Mon, 01 Jan 2026 10:00:00 +0000",
    "Content-Type: text/plain; charset=utf-8", "", "Hi team, question one.", "",
])
r = inbound(raw1)
check("inbound accepted", r.status_code == 200 and r.json().get("kind") == "received" and r.json().get("threadId"), r.text)
thread_id = r.json()["threadId"]
r = admin.get("/api/inbox/threads?limit=50")
check("thread listed", r.status_code == 200 and any(t["id"] == thread_id for t in r.json()["data"]), r.text[:160])
check("thread counts", admin.get("/api/inbox/threads/counts").status_code == 200)
r = admin.get("/api/inbox/threads?search=question")
check("thread search", r.status_code == 200 and any(t["id"] == thread_id for t in r.json()["data"]), r.text[:160])
r = admin.get("/api/inbox/threads?inbox=support@mail.example.com")
check("thread inbox filter", r.status_code == 200 and any(t["id"] == thread_id for t in r.json()["data"]), r.text[:160])
r = admin.get(f"/api/inbox/threads/{thread_id}")
check("thread detail has message", r.status_code == 200 and len(r.json()["messages"]) == 1, r.text[:160])
check("thread mark read", admin.post(f"/api/inbox/threads/{thread_id}/mark-read").status_code == 200)
check("thread mark unread", admin.post(f"/api/inbox/threads/{thread_id}/mark-unread").status_code == 200)
check("thread state star", admin.patch(f"/api/inbox/threads/{thread_id}/state", json={"isStarred": True}).status_code == 200)
check("thread state persisted", admin.get(f"/api/inbox/threads/{thread_id}").json().get("is_starred") in (1, True))
raw2 = "\r\n".join([
    "From: Alice <alice@example.com>", "To: support@mail.example.com", "Subject: Re: E2E question",
    "Message-ID: <e2e-2@example.com>", "In-Reply-To: <e2e-1@example.com>", "References: <e2e-1@example.com>",
    "Date: Mon, 01 Jan 2026 11:00:00 +0000", "Content-Type: text/plain; charset=utf-8", "", "Follow-up answer.", "",
])
r = inbound(raw2)
check("inbound reply threads", r.status_code == 200 and r.json()["threadId"] == thread_id, r.text)
check("thread now has 2 messages", len(admin.get(f"/api/inbox/threads/{thread_id}").json()["messages"]) == 2)
people = admin.get("/api/inbox/people?limit=50").json()["data"]
alice = next((p for p in people if p["email"] == "alice@example.com"), None)
check("person created", alice is not None and alice["email_count"] >= 2, people)
r = admin.get("/api/inbox/people?search=alice")
check("people search", r.status_code == 200 and any(p["email"] == "alice@example.com" for p in r.json()["data"]), r.text[:160])
if alice:
    check("person detail", admin.get(f"/api/inbox/people/{alice['id']}").status_code == 200)
    check("person thread", len(admin.get(f"/api/inbox/people/{alice['id']}/thread").json()["messages"]) >= 2)
    check("person mark read", admin.post(f"/api/inbox/people/{alice['id']}/mark-read").status_code == 200)
# attachment
boundary = "e2e-boundary"
att = "\r\n".join([
    "From: Bob <bob@example.com>", "To: support@mail.example.com", "Subject: E2E attachment",
    "Message-ID: <e2e-3@example.com>", f"Content-Type: multipart/mixed; boundary={boundary}", "",
    f"--{boundary}", "Content-Type: text/plain", "", "See attached.", "",
    f"--{boundary}", "Content-Type: text/plain; name=note.txt", "Content-Disposition: attachment; filename=note.txt",
    "Content-Transfer-Encoding: base64", "", base64.b64encode(b"attachment body").decode(), "", f"--{boundary}--", "",
])
r = inbound(att)
check("inbound with attachment", r.status_code == 200, r.text)
att_thread = r.json().get("threadId")
att_rows = admin.get(f"/api/inbox/threads/{att_thread}").json().get("attachments", [])
check("attachment metadata", len(att_rows) == 1 and att_rows[0]["filename"] == "note.txt", att_rows)
if att_rows:
    key = scalar("SELECT r2_key FROM attachments WHERE id=?", (att_rows[0]["id"],))
    check("attachment stored on disk", key and os.path.exists(os.path.join(DATA_DIR, key)), key)
    r = admin.get(f"/api/inbox/attachments/{att_rows[0]['id']}")
    check("attachment download", r.status_code == 200 and r.content == b"attachment body", r.status_code)
    check("attachment download type", r.headers.get("content-disposition", "").startswith("attachment;"), r.headers)
# A sender-declared type is echoed, but the response is always a download: the
# bytes never render as a document on this origin.
html_boundary = "e2e-html"
html_att = "\r\n".join([
    "From: Bob <bob@example.com>", "To: support@mail.example.com", "Subject: E2E html attachment",
    "Message-ID: <e2e-att-html@example.com>", f"Content-Type: multipart/mixed; boundary={html_boundary}", "",
    f"--{html_boundary}", "Content-Type: text/plain", "", "See attached.", "",
    f"--{html_boundary}", "Content-Type: text/html; charset=utf-8",
    "Content-Disposition: attachment; filename*=UTF-8''r%C3%A9sum%C3%A9%20%28final%29.html",
    "Content-Transfer-Encoding: base64", "", base64.b64encode(b"<script>alert(1)</script>").decode(),
    "", f"--{html_boundary}--", "",
])
r = inbound(html_att)
check("inbound with html attachment", r.status_code == 200, r.text)
html_rows = admin.get(f"/api/inbox/threads/{r.json().get('threadId')}").json().get("attachments", [])
check("attachment unicode filename", len(html_rows) == 1 and html_rows[0]["filename"] == "résumé (final).html", html_rows)
if html_rows:
    d = admin.get(f"/api/inbox/attachments/{html_rows[0]['id']}")
    cd = d.headers.get("content-disposition", "")
    check("attachment type respected", d.headers.get("content-type") == "text/html", d.headers.get("content-type"))
    check("attachment forced to download", cd.startswith("attachment;"), cd)
    check("attachment carries rfc 5987 name", "filename*=UTF-8''r%C3%A9sum%C3%A9%20%28final%29.html" in cd, cd)
    check("attachment is nosniff", d.headers.get("x-content-type-options") == "nosniff", dict(d.headers))
    check("attachment is sandboxed", "sandbox" in (d.headers.get("content-security-policy") or ""), dict(d.headers))
# A crafted filename must not escape the data directory.
trav = "\r\n".join([
    "From: Eve <eve@example.com>", "To: support@mail.example.com", "Subject: E2E traversal",
    "Message-ID: <e2e-trav@example.com>", f"Content-Type: multipart/mixed; boundary={boundary}", "",
    f"--{boundary}", "Content-Type: text/plain", "", "See attached.", "",
    f"--{boundary}", "Content-Type: text/plain", 'Content-Disposition: attachment; filename="../../evil.txt"',
    "Content-Transfer-Encoding: base64", "", base64.b64encode(b"escape attempt").decode(), "", f"--{boundary}--", "",
])
r = inbound(trav)
trav_thread = r.json().get("threadId") if r.status_code == 200 else None
trav_key = scalar("SELECT r2_key FROM attachments WHERE email_id IN (SELECT id FROM inbox_emails WHERE thread_id=?)", (trav_thread,)) if trav_thread else None
check("attachment filename sanitised", bool(trav_key) and ".." not in trav_key.replace("attachments/", "", 1)
      and os.path.abspath(os.path.join(DATA_DIR, trav_key)).startswith(os.path.abspath(DATA_DIR) + os.sep), trav_key)
detail = admin.get(f"/api/inbox/threads/{thread_id}").json()
check("thread detail shape", isinstance(detail.get("person"), dict) and isinstance(detail.get("thread"), list)
      and detail["person"].get("email") == "alice@example.com", list(detail)[:8])
check("thread messages carry attachments key", all("attachments" in m for m in detail.get("thread", [])), detail.get("thread", [])[:1])
check("thread messages carry spam_score key", all("spam_score" in m for m in detail.get("thread", [])), detail.get("thread", [])[:1])

# Envelope recipient: a BCC has a To: header that names someone else.
bcc = "\r\n".join([
    "From: Carol <carol@example.com>", "To: undisclosed-recipients:;",
    "Subject: E2E envelope", "Message-ID: <e2e-envelope@example.com>",
    "Date: Mon, 01 Jan 2026 12:00:00 +0000", "Content-Type: text/plain; charset=utf-8", "",
    "Delivered to the envelope recipient.", "",
])
r = inbound(bcc, headers={"x-emailflare-rcpt": "sales@mail.example.com"})
check("inbound accepts envelope recipient", r.status_code == 200, r.text)
if r.status_code == 200:
    d = admin.get(f"/api/inbox/threads/{r.json()['threadId']}").json()
    check("envelope recipient chose the inbox",
          d["messages"][0]["inbox_address"] == "sales@mail.example.com", d["messages"][0])

# Spam score supplied by the front-end.
scored = "\r\n".join([
    "From: Dave <dave@example.com>", "To: support@mail.example.com",
    "Subject: E2E scored", "Message-ID: <e2e-scored@example.com>",
    "Date: Mon, 01 Jan 2026 12:30:00 +0000", "Content-Type: text/plain; charset=utf-8", "",
    "Scored message.", "",
])
r = inbound(scored, headers={"x-emailflare-spam-score": "3.5"})
check("inbound accepts spam score", r.status_code == 200, r.text)
if r.status_code == 200:
    d = admin.get(f"/api/inbox/threads/{r.json()['threadId']}").json()
    check("spam score stored", d["messages"][0]["spam_score"] == 3.5, d["messages"][0].get("spam_score"))

# Without the HTTP header, a score header already on the message is used.
inline = "\r\n".join([
    "From: Erin <erin@example.com>", "To: support@mail.example.com",
    "Subject: E2E inline score", "Message-ID: <e2e-inline-score@example.com>",
    "X-Cf-Spamh-Score: 2", "Date: Mon, 01 Jan 2026 12:45:00 +0000",
    "Content-Type: text/plain; charset=utf-8", "", "Inline score.", "",
])
r = inbound(inline)
check("inbound reads message spam header", r.status_code == 200, r.text)
if r.status_code == 200:
    d = admin.get(f"/api/inbox/threads/{r.json()['threadId']}").json()
    check("message spam header stored", d["messages"][0]["spam_score"] == 2.0, d["messages"][0].get("spam_score"))

# A malformed score must not reject the message.
malformed = "\r\n".join([
    "From: Frank <frank@example.com>", "To: support@mail.example.com",
    "Subject: E2E bad score", "Message-ID: <e2e-bad-score@example.com>",
    "Date: Mon, 01 Jan 2026 13:00:00 +0000", "Content-Type: text/plain; charset=utf-8", "",
    "Bad score header.", "",
])
r = inbound(malformed, headers={"x-emailflare-spam-score": "not-a-number"})
check("malformed spam score ignored", r.status_code == 200, r.text)
if r.status_code == 200:
    d = admin.get(f"/api/inbox/threads/{r.json()['threadId']}").json()
    check("malformed spam score stored as null", d["messages"][0]["spam_score"] is None, d["messages"][0].get("spam_score"))

# Sender authentication: the standard header is parsed into verdicts.
authd = "\r\n".join([
    "From: Grace <grace@example.com>", "To: support@mail.example.com",
    "Subject: E2E auth results", "Message-ID: <e2e-auth@example.com>",
    "Authentication-Results: mx.example.net; spf=pass smtp.mailfrom=example.com;"
    " dkim=fail header.d=example.com; dmarc=pass header.from=example.com",
    "Date: Mon, 01 Jan 2026 13:15:00 +0000", "Content-Type: text/plain; charset=utf-8", "",
    "Authenticated message.", "",
])
r = inbound(authd)
check("inbound accepts auth results", r.status_code == 200, r.text)
if r.status_code == 200:
    d = admin.get(f"/api/inbox/threads/{r.json()['threadId']}").json()
    m = d["messages"][0]
    check("auth verdicts stored", (m["spf"], m["dkim"], m["dmarc"]) == ("pass", "fail", "pass"),
          (m.get("spf"), m.get("dkim"), m.get("dmarc")))

# No header at all is absence of evidence, not failure.
plain = "\r\n".join([
    "From: Heidi <heidi@example.com>", "To: support@mail.example.com",
    "Subject: E2E no auth results", "Message-ID: <e2e-no-auth@example.com>",
    "Date: Mon, 01 Jan 2026 13:20:00 +0000", "Content-Type: text/plain; charset=utf-8", "",
    "No authentication results.", "",
])
r = inbound(plain)
check("inbound accepts message without auth results", r.status_code == 200, r.text)
if r.status_code == 200:
    d = admin.get(f"/api/inbox/threads/{r.json()['threadId']}").json()
    m = d["messages"][0]
    check("absent auth verdicts stay null", (m["spf"], m["dkim"], m["dmarc"]) == (None, None, None),
          (m.get("spf"), m.get("dkim"), m.get("dmarc")))

# ── Trust labels ────────────────────────────────────────────────────────────
# A declaration is per inbox and grants nothing; the label is for the owner.
inbox_id = next(i["id"] for i in admin.get("/api/inbox/inboxes").json()
                if i["email"] == "support@mail.example.com")

r = admin.post(f"/api/inbox/inboxes/{inbox_id}/trusted-senders",
               json={"sender": "trusted.test", "scope": "domain"})
check("trusted sender added", r.status_code == 200 and r.json()["scope"] == "domain", r.text[:160])
trusted_row = r.json().get("id") if r.status_code == 200 else None
r = admin.get(f"/api/inbox/inboxes/{inbox_id}/trusted-senders")
check("trusted sender listed", r.status_code == 200
      and any(row["sender"] == "trusted.test" for row in r.json()["data"]), r.text[:160])

# Prior correspondence: the inbox has written to this address before.
admin.post("/api/inbox/compose", json={"from": "support@mail.example.com",
                                       "to": "known@example.com",
                                       "subject": "E2E first contact", "text": "hello"})


def trust_of(resp):
    if resp.status_code != 200:
        return {}
    return admin.get(f"/api/inbox/threads/{resp.json()['threadId']}").json()["messages"][0]


def inbound_from(sender, subject, mid, extra=()):
    return inbound("\r\n".join([
        f"From: {sender}", "To: support@mail.example.com", f"Subject: {subject}",
        f"Message-ID: <{mid}@example.com>", *extra,
        "Date: Mon, 01 Jan 2026 14:00:00 +0000",
        "Content-Type: text/plain; charset=utf-8", "", "Body.", "",
    ]))


m = trust_of(inbound_from("A <a@trusted.test>", "E2E trusted", "e2e-trusted",
                          ("Authentication-Results: mx.test; dmarc=pass header.from=trusted.test",)))
check("trust: declared sender is trusted",
      m.get("trust") == "trusted" and m.get("trust_reason") == "declared", m.get("trust"))

m = trust_of(inbound_from("Internal <agent@mail.example.com>", "E2E internal", "e2e-internal"))
check("trust: instance domain is internal", m.get("trust") == "internal", m.get("trust"))

m = trust_of(inbound_from("Stranger <stranger@far.test>", "E2E unknown", "e2e-unknown",
                          ("Authentication-Results: mx.test; dmarc=pass header.from=far.test",)))
check("trust: authenticated stranger is unknown", m.get("trust") == "unknown", m.get("trust"))

m = trust_of(inbound_from("Spoof <spoofer@bad.test>", "E2E unauthenticated", "e2e-unauthenticated",
                          ("Authentication-Results: mx.test; dmarc=fail header.from=bad.test",)))
check("trust: failed dmarc is unauthenticated", m.get("trust") == "unauthenticated", m.get("trust"))

m = trust_of(inbound_from("Spammy <spammy@bad.test>", "E2E suspicious", "e2e-suspicious",
                          ("Authentication-Results: mx.test; dmarc=fail header.from=bad.test",
                           "X-Cf-Spamh-Score: 4")))
check("trust: failed dmarc plus spam is suspicious", m.get("trust") == "suspicious", m.get("trust"))

m = trust_of(inbound_from("Known <known@example.com>", "E2E known", "e2e-known"))
check("trust: prior correspondence is known",
      m.get("trust") == "known" and m.get("trust_reason") == "prior_correspondence", m.get("trust"))

r = admin.delete(f"/api/inbox/inboxes/{inbox_id}/trusted-senders/{trusted_row}")
check("trusted sender deleted", r.status_code == 200, r.text[:160])

# ── Labels ──────────────────────────────────────────────────────────────────
# Junk is a place, not a blocked state, and labels are the workflow state.
r = inbound_from("Spoof <spoofer@bad.test>", "E2E labels", "e2e-labels",
                 ("Authentication-Results: mx.test; dmarc=fail header.from=bad.test",))
check("labels: inbound accepted", r.status_code == 200, r.text[:160])
label_thread = r.json()["threadId"] if r.status_code == 200 else None

detail = admin.get(f"/api/inbox/threads/{label_thread}").json()
check("labels: failed dmarc labelled unauthenticated",
      "unauthenticated" in detail.get("labels", []), detail.get("labels"))

r = admin.post(f"/api/inbox/threads/{label_thread}/labels", json={"label": "Needs-Reply"})
check("labels: owner label added", r.status_code == 201 and r.json()["label"] == "needs-reply",
      r.text[:160])

r = admin.get(f"/api/inbox/threads/{label_thread}/labels")
check("labels: listed", r.status_code == 200 and "needs-reply" in r.json()["data"], r.text[:160])

r = admin.get("/api/inbox/threads", params={"label": "needs-reply"})
check("labels: filter by label", r.status_code == 200
      and [t["id"] for t in r.json()["data"]] == [label_thread], r.text[:200])

listed = admin.get("/api/inbox/threads", params={"inbox": "support@mail.example.com"}).json()["data"]
check("labels: thread list carries labels",
      any(t["id"] == label_thread and "needs-reply" in t["labels"] for t in listed))

r = admin.post(f"/api/inbox/threads/{label_thread}/labels", json={"label": "junk"})
check("labels: move to junk", r.status_code == 201, r.text[:160])
listed = admin.get("/api/inbox/threads", params={"inbox": "support@mail.example.com"}).json()["data"]
check("labels: junk hidden from inbox", all(t["id"] != label_thread for t in listed))
junk = admin.get("/api/inbox/threads", params={"view": "junk"}).json()["data"]
check("labels: junk view lists it", any(t["id"] == label_thread for t in junk))
counts = admin.get("/api/inbox/threads/counts").json()
check("labels: junk counted", counts.get("junk", 0) >= 1, counts)

r = admin.delete(f"/api/inbox/threads/{label_thread}/labels/junk")
check("labels: restored from junk", r.status_code == 200, r.text[:160])
listed = admin.get("/api/inbox/threads", params={"inbox": "support@mail.example.com"}).json()["data"]
check("labels: restored thread back in inbox", any(t["id"] == label_thread for t in listed))

r = admin.post(f"/api/inbox/threads/{label_thread}/labels", json={"label": "bad label!"})
check("labels: invalid label rejected", r.status_code == 400, r.text[:160])

r = admin.delete(f"/api/inbox/threads/{label_thread}/labels/needs-reply")
check("labels: owner label removed", r.status_code == 200, r.text[:160])
# bounce
bounce = "\r\n".join([
    "From: Mailer Daemon <mailer-daemon@example.com>", "To: support@mail.example.com",
    "Subject: Delivery Status Notification (Failure)", "Message-ID: <e2e-bounce@example.com>",
    "Content-Type: multipart/report; report-type=delivery-status; boundary=bb", "",
    "--bb", "Content-Type: text/plain", "", "Your message could not be delivered.",
    "Final-Recipient: rfc822; bounce@example.com", "Status: 5.1.1", "--bb--", "",
])
r = inbound(bounce)
check("bounce classified", r.status_code == 200 and r.json().get("kind") == "bounce", r.text)
check("bounce suppressed", scalar("SELECT reason FROM suppressions WHERE email=?", ("bounce@example.com",)) in ("hard_bounce", "soft_bounce"))
r = admin.get("/api/suppressions?search=bounce")
check("suppressions search", r.status_code == 200 and any(x["email"] == "bounce@example.com" for x in r.json()["data"]), r.text[:160])
# complaint (ARF)
complaint = "\r\n".join([
    "From: complaint@example.com", "To: support@mail.example.com", "Subject: Complaint",
    "Message-ID: <e2e-complaint@example.com>",
    "Content-Type: multipart/report; report-type=feedback-report; boundary=cc", "",
    "--cc", "Content-Type: text/plain", "", "This is a complaint about a message.",
    "Original-Recipient: rfc822; complaint@example.com", "--cc--", "",
])
r = inbound(complaint)
check("complaint classified", r.status_code == 200 and r.json().get("kind") == "complaint", r.text)
check("complaint suppressed", scalar("SELECT reason FROM suppressions WHERE email=?", ("complaint@example.com",)) == "complaint")
# compose
r = admin.post("/api/inbox/compose", json={"from": "support@mail.example.com", "to": "alice@example.com",
                                           "subject": "Re: E2E question", "text": "Our reply.",
                                           "inReplyTo": "<e2e-2@example.com>"})
check("compose reply", r.status_code == 200 and r.json().get("ok") is True, r.text)
compose_thread = r.json().get("threadId")
detail = admin.get(f"/api/inbox/threads/{compose_thread}").json()
check("thread includes outbound", any(m.get("direction") == "outbound" for m in detail["messages"]), [m.get("direction") for m in detail["messages"]])
check("sent inbox row", scalar("SELECT status FROM sent_inbox_emails WHERE thread_id=?", (compose_thread,)) == "sent")
# inbox templates
r = admin.post("/api/inbox/templates", json={"slug": "e2e-inbox", "subject": "Thanks {{name}}", "bodyHtml": "<p>Thanks</p>"})
check("inbox template create", r.status_code in (200, 201), r.text)
tpl_id = r.json().get("id") or scalar("SELECT id FROM inbox_templates WHERE slug=?", ("e2e-inbox",))
check("inbox template update", admin.put(f"/api/inbox/templates/{tpl_id}", json={"slug": "e2e-inbox", "subject": "Thanks!", "bodyHtml": "<p>Thanks!</p>"}).status_code == 200)
check("inbox template delete", admin.delete(f"/api/inbox/templates/{tpl_id}").status_code == 200)
# sequences
steps = [{"subject": "E2E Step 1", "html": "<p>one</p>", "delayMinutes": 0},
         {"subject": "E2E Step 2", "text": "two", "delayMinutes": 0}]
r = admin.post("/api/inbox/sequences", json={"name": "E2E Sequence", "steps": steps})
check("sequence create", r.status_code in (200, 201), r.text)
seq_id = r.json().get("id") or scalar("SELECT id FROM sequences WHERE name=?", ("E2E Sequence",))
r = admin.post(f"/api/inbox/sequences/{seq_id}/enroll", json={"personId": alice["id"], "from": "support@mail.example.com"})
check("sequence enroll", r.status_code in (200, 201), r.text)

print("── websocket notifications ───────────────────────────────────────")
try:
    from websockets.sync.client import connect as ws_connect
    cookie = "ef_session=" + admin.cookies.get("ef_session")
    with ws_connect(WS_BASE + "/api/notifications/ws", additional_headers={"Cookie": cookie}) as ws:
        hello = json.loads(ws.recv(timeout=5))
        check("websocket connects", hello.get("type") == "connected" and hello.get("userId") == admin_id, hello)
        ws_raw = "\r\n".join([
            "From: Wanda <wanda@example.com>", "To: support@mail.example.com", "Subject: WS ping",
            "Message-ID: <e2e-ws@example.com>", "Content-Type: text/plain; charset=utf-8", "", "ping", "",
        ])
        inbound(ws_raw)
        event = json.loads(ws.recv(timeout=5))
        check("websocket receives new_email", event.get("type") == "new_email" and event.get("subject") == "WS ping", event)
except Exception as exc:  # noqa: BLE001
    check("websocket notifications", False, repr(exc))

print("── webhooks / push / misc ─────────────────────────────────────────")
r = admin.post("/api/webhooks", json={"url": f"http://127.0.0.1:{HOOK_PORT}/hook", "events": ["email.sent"]})
check("webhook create", r.status_code in (200, 201) and r.json().get("secret"), r.text)
hook_id, hook_secret = r.json()["id"], r.json()["secret"]
send({"from": "hello@mail.example.com", "to": "hook@example.com", "subject": "E2E webhook", "text": "hook"})
time.sleep(2)
check("webhook delivered", len(received_hooks) >= 1, len(received_hooks))
if received_hooks:
    headers, body = received_hooks[-1]
    expected = hmac.new(hook_secret.encode(), body, hashlib.sha256).hexdigest()
    check("webhook HMAC signature", headers.get("x-emailflare-signature") == "sha256=" + expected, headers.get("x-emailflare-signature"))
    check("webhook event header", headers.get("x-emailflare-event") == "email.sent", headers.get("x-emailflare-event"))
    check("webhook JSON event", json.loads(body).get("event") == "email.sent", body[:100])
check("webhook delete", admin.delete(f"/api/webhooks/{hook_id}").status_code == 200)
r = admin.post("/api/push/subscriptions", json={"endpoint": "https://push.example.com/e2e", "p256dh": "key", "auth": "auth"})
check("push subscribe", r.status_code in (200, 201), r.text)
check("push list", any(p["endpoint"] == "https://push.example.com/e2e" for p in admin.get("/api/push/subscriptions").json()))
check("push delete", admin.delete("/api/push/subscriptions", params={"endpoint": "https://push.example.com/e2e"}).status_code == 200)
r = admin.post("/api/playground/send", json={"from": "hello@mail.example.com", "to": "play@example.com", "subject": "E2E playground", "text": "play"})
check("playground send", r.status_code == 200 and r.json().get("status") == 200, r.text[:160])
r = admin.get("/api/cloudflare/status")
check("cloudflare status", r.status_code == 200 and r.json().get("mailDriver") == "log", r.text)
r = admin.get("/api/audit?limit=20")
check("audit log", r.status_code == 200 and len(r.json()["data"]) > 5, r.text[:120])
r = admin.get("/api/nope")
check("api 404 is JSON", r.status_code == 404 and r.json().get("error") == "Not found", r.text)
r = requests.get(BASE + "/", timeout=10)
check("dashboard served", r.status_code == 200 and "EmailFlare" in r.text, r.status_code)

print("── invites / users ────────────────────────────────────────────────")
r = admin.post("/api/admin/invites", json={"email": "member@example.com", "userType": "member", "accessTypes": ["inbox"]})
check("invite create", r.status_code in (200, 201) and r.json().get("token"), r.text)
invite_token = r.json()["token"]
check("invite details", requests.get(BASE + f"/api/invites/{invite_token}").status_code == 200)
r = member.post(BASE + f"/api/invites/{invite_token}", json={"name": "Member", "password": "password123"})
check("invite accept", r.status_code in (200, 201), r.text)
r = member.get(BASE + "/api/auth/me")
check("member session", r.status_code == 200 and r.json()["user_type"] == "member", r.text)
member_id = r.json()["id"]
check("member can read inbox", member.get("/api/inbox/threads").status_code == 200)
check("member cannot list keys", member.get("/api/keys").status_code == 403)
check("used invite rejected", requests.post(BASE + f"/api/invites/{invite_token}", json={"name": "X", "password": "password123"}).status_code == 404)
users = admin.get("/api/admin/users").json()
check("admin users list", any(u["id"] == member_id for u in users), users)
check("assign member to inbox", admin.post(f"/api/inbox/inboxes/{inbox_id}/members", json={"userId": member_id}).status_code in (200, 201))
r = member.get("/api/inbox/threads")
check("member scoped thread list", r.status_code == 200 and r.json()["total"] >= 1, r.text[:160])
r = member.get("/api/inbox/threads?search=question")
check("member thread search", r.status_code == 200 and r.json()["total"] >= 1, r.text[:160])
r = member.get("/api/inbox/threads?inbox=sales@mail.example.com")
check("member cannot see unassigned inbox", r.status_code == 200 and r.json()["total"] == 0, r.text[:160])
check("member thread counts", member.get("/api/inbox/threads/counts").status_code == 200)
r = member.get("/api/inbox/people?search=alice")
check("member people search", r.status_code == 200 and any(p["email"] == "alice@example.com" for p in r.json()["data"]), r.text[:160])
try:
    member_cookie = "ef_session=" + member.cookies.get("ef_session")
    with ws_connect(WS_BASE + "/api/notifications/ws", additional_headers={"Cookie": member_cookie}) as ws:
        hello = json.loads(ws.recv(timeout=5))
        check("member websocket connects", hello.get("type") == "connected" and hello.get("userId") == member_id, hello)
        assigned_raw = "\r\n".join([
            "From: Assigned <assigned@example.com>", "To: support@mail.example.com", "Subject: WS member assigned",
            "Message-ID: <e2e-ws-member@example.com>", "Content-Type: text/plain; charset=utf-8", "", "assigned", "",
        ])
        inbound(assigned_raw)
        event = json.loads(ws.recv(timeout=5))
        check("member receives assigned inbox event", event.get("type") == "new_email" and event.get("subject") == "WS member assigned", event)
        unassigned_raw = "\r\n".join([
            "From: Unassigned <unassigned@example.com>", "To: sales@mail.example.com", "Subject: WS member unassigned",
            "Message-ID: <e2e-ws-unassigned@example.com>", "Content-Type: text/plain; charset=utf-8", "", "unassigned", "",
        ])
        inbound(unassigned_raw)
        try:
            leaked = json.loads(ws.recv(timeout=2))
        except TimeoutError:
            leaked = None
        check("member does not receive unassigned inbox event", leaked is None, leaked)
except Exception as exc:  # noqa: BLE001
    check("member websocket isolation", False, repr(exc))
check("admin user update", admin.patch(f"/api/admin/users/{member_id}", json={"name": "Member Renamed", "userType": "member"}).status_code == 200)
check("admin user delete", admin.delete(f"/api/admin/users/{member_id}").status_code == 200)

print("── agent access ───────────────────────────────────────────────────")
def iso_z(dt):
    return dt.strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"

r = admin.post("/api/admin/users", json={"name": "Support Agent", "email": "agent@mail.example.com",
                                        "userType": "member", "accessTypes": ["inbox"],
                                        "loginDisabled": True, "createInbox": True})
check("create account in one call", r.status_code == 201 and r.json()["login_disabled"] is True, r.text)
agent_id = r.json()["id"]
agent_inbox_id = r.json().get("inboxId")
check("account mailbox created", r.json().get("inboxCreated") is True and bool(agent_inbox_id), r.text)
members = admin.get(f"/api/inbox/inboxes/{agent_inbox_id}/members").json()
check("account is a mailbox member", any(m["id"] == agent_id for m in members), members)
check("duplicate account rejected",
      admin.post("/api/admin/users", json={"name": "Dup", "email": "agent@mail.example.com"}).status_code == 409)
no_box = admin.post("/api/admin/users",
                    json={"name": "No Box", "email": "nobox@mail.example.com", "createInbox": False})
check("account can be created without a mailbox",
      no_box.status_code == 201 and no_box.json()["inboxId"] is None, no_box.text)
shared = admin.post("/api/inbox/inboxes", json={"email": "shared@mail.example.com"})
shared_inbox_id = shared.json().get("id")
r = admin.post("/api/admin/users",
               json={"name": "Shared", "email": "shared@mail.example.com", "createInbox": True})
check("existing mailbox is reused",
      r.status_code == 201 and r.json().get("inboxCreated") is False
      and r.json().get("inboxId") == shared_inbox_id, r.text)
# Give the account a known hash: a *correct* password must still be refused.
_salt = b"e2e-agent-salt!!"
_dk = hashlib.pbkdf2_hmac("sha256", b"agentpass123", _salt, 100_000, 32)
_conn = db()
_conn.execute("UPDATE users SET password_hash = ? WHERE id = ?",
              ("$pbkdf2-sha256$v=1${}${}".format(base64.b64encode(_salt).decode(),
                                                base64.b64encode(_dk).decode()), agent_id))
_conn.commit()
_conn.close()
r = requests.post(BASE + "/api/auth/login", json={"email": "agent@mail.example.com", "password": "agentpass123"})
check("agent password login blocked", r.status_code == 403, r.text)
check("unknown access type rejected",
      admin.post("/api/admin/users", json={"name": "Bad", "email": "bad@example.com", "accessTypes": ["root"]}).status_code == 400)

r = admin.post("/api/keys", json={"name": "Agent token", "type": "live", "scope": "global", "userId": agent_id})
check("bound key created", r.status_code in (200, 201) and r.json().get("user_id") == agent_id, r.text)
agent_key, agent_key_id = r.json()["key"], r.json()["id"]
AGENT = {"Authorization": f"Bearer {agent_key}"}
bound = next((k for k in admin.get("/api/keys").json() if k["id"] == agent_key_id), None)
check("key list shows binding", bound is not None and bound.get("user_email") == "agent@mail.example.com", bound)

check("agent reads with bearer token", requests.get(BASE + "/api/inbox/threads", headers=AGENT).status_code == 200)
r = requests.get(BASE + "/api/inbox/threads?inbox=sales@mail.example.com", headers=AGENT)
check("agent cannot probe another inbox", r.status_code == 200 and r.json()["total"] == 0, r.text[:160])
check("agent cannot list keys", requests.get(BASE + "/api/keys", headers=AGENT).status_code == 403)
check("agent cannot create users",
      requests.post(BASE + "/api/admin/users", headers=AGENT, json={"name": "X", "email": "x@example.com"}).status_code == 403)
check("agent cannot change password",
      requests.post(BASE + "/api/auth/change-password", headers=AGENT,
                    json={"currentPassword": "a", "newPassword": "bbbbbbbb"}).status_code == 403)
check("agent cannot manage totp", requests.post(BASE + "/api/auth/totp/setup", headers=AGENT).status_code == 403)
check("send-only key cannot read inbox",
      requests.get(BASE + "/api/inbox/threads", headers={"Authorization": f"Bearer {live_key}"}).status_code == 401)

agent_raw = "\r\n".join([
    "From: Dana <dana@example.com>", "To: agent@mail.example.com", "Subject: Agent hello",
    "Message-ID: <e2e-agent-1@example.com>", "Content-Type: text/plain; charset=utf-8", "", "hello agent", "",
])
r = inbound(agent_raw)
agent_thread = r.json().get("threadId")
r = requests.get(BASE + "/api/inbox/threads", headers=AGENT)
check("agent sees its own mail", r.status_code == 200 and any(t["id"] == agent_thread for t in r.json()["data"]), r.text[:160])
check("thread list returns a cursor", isinstance(r.json().get("cursor"), str), r.json().get("cursor"))
check("agent cannot read another mailbox thread",
      requests.get(BASE + f"/api/inbox/threads/{thread_id}", headers=AGENT).status_code in (403, 404))

past = iso_z(datetime.now(timezone.utc) - timedelta(hours=1))
r = requests.get(BASE + "/api/inbox/threads", headers=AGENT, params={"since": past})
check("since returns activity after the bound", r.status_code == 200 and r.json()["total"] >= 1, r.text[:160])
agent_cursor = r.json()["cursor"]
r = requests.get(BASE + "/api/inbox/threads", headers=AGENT, params={"since": agent_cursor})
check("cursor excludes everything already seen", r.json()["total"] == 0 and r.json()["cursor"] == agent_cursor, r.text[:160])
r = requests.get(BASE + "/api/inbox/threads/counts", headers=AGENT, params={"since": agent_cursor})
check("counts newSince is zero at the cursor", r.json().get("newSince") == 0, r.text[:160])
r = requests.get(BASE + "/api/inbox/threads/counts", headers=AGENT, params={"since": past})
check("counts newSince counts new mail", r.json().get("newSince") >= 1, r.text[:160])
check("bad since rejected",
      requests.get(BASE + "/api/inbox/threads", headers=AGENT, params={"since": "yesterday"}).status_code == 400)

r = requests.post(BASE + "/api/inbox/compose", headers=AGENT,
                  json={"from": "agent@mail.example.com", "to": "alice@example.com",
                        "subject": "Agent reply", "text": "on it"})
check("agent composes from its mailbox", r.status_code == 200 and r.json().get("ok") is True, r.text[:160])
r = requests.post(BASE + "/api/inbox/compose", headers=AGENT,
                  json={"from": "support@mail.example.com", "to": "alice@example.com",
                        "subject": "Agent spoof", "text": "no"})
check("agent cannot compose from another mailbox", r.status_code == 403, r.text[:160])

idem_headers = dict(AGENT, **{"Idempotency-Key": "agent-reply-1"})
idem_body = {"from": "agent@mail.example.com", "to": "alice@example.com",
             "subject": "Agent idempotent", "text": "once"}
r1 = requests.post(BASE + "/api/inbox/compose", headers=idem_headers, json=idem_body)
r2 = requests.post(BASE + "/api/inbox/compose", headers=idem_headers, json=idem_body)
check("compose replay is cached",
      r1.status_code == 200 and r2.json().get("cached") is True and r1.json()["id"] == r2.json()["id"], r2.text[:160])
check("compose sent exactly once",
      scalar("SELECT COUNT(*) FROM sent_inbox_emails WHERE thread_id=?", (r1.json()["threadId"],)) == 1)

r = requests.post(BASE + "/v1/send", headers=AGENT,
                  json={"from": "agent@mail.example.com", "to": "buddy@example.com",
                        "subject": "Agent send", "text": "hi"})
check("bound key sends from its own mailbox", r.status_code == 200, r.text[:160])
r = requests.post(BASE + "/v1/send", headers=AGENT,
                  json={"from": "hello@other.example.com", "to": "buddy@example.com",
                        "subject": "Agent spoof", "text": "no"})
check("bound key cannot send from another domain", r.status_code == 403, r.text[:160])

check("revoke bound key", admin.delete(f"/api/keys/{agent_key_id}").status_code == 200)
check("revoked bound key rejected", requests.get(BASE + "/api/inbox/threads", headers=AGENT).status_code == 401)

print("── totp / password ────────────────────────────────────────────────")
r = admin.get("/api/auth/totp/status")
check("totp starts off", r.status_code == 200 and r.json()["enabled"] is False, r.text)
r = admin.post("/api/auth/totp/setup")
secret = r.json()["secret"]
check("totp setup secret", r.status_code == 200 and len(secret) >= 16 and r.json()["otpauthUrl"].startswith("otpauth://"), r.text)
code = totp(secret)
r = admin.post("/api/auth/totp/enable", json={"code": code})
check("totp enable + backup codes", r.status_code == 200 and len(r.json().get("backupCodes", [])) == 8, r.text)
r_setup = admin.post("/api/auth/totp/setup")
check("totp setup refuses to reset an enabled secret", r_setup.status_code == 400, r_setup.text)
backup = r.json()["backupCodes"][0]
r = fresh.post(BASE + "/api/auth/login", json={"email": "admin@example.com", "password": "password123"})
check("totp login blocked without code", r.status_code == 401 and "totp_required" in r.text, r.text)
r = fresh.post(BASE + "/api/auth/login", json={"email": "admin@example.com", "password": "password123"},
               headers={"X-EmailFlare-OTP": totp(secret)})
check("totp login with code", r.status_code == 200, r.text)
fresh.post(BASE + "/api/auth/logout")
r = fresh.post(BASE + "/api/auth/login", json={"email": "admin@example.com", "password": "password123"},
               headers={"X-EmailFlare-OTP": backup})
check("totp backup code login", r.status_code == 200, r.text)
fresh.post(BASE + "/api/auth/logout")
r = fresh.post(BASE + "/api/auth/login", json={"email": "admin@example.com", "password": "password123"},
               headers={"X-EmailFlare-OTP": backup})
check("totp backup code single-use", r.status_code == 401, r.text)
r = admin.post("/api/auth/totp/disable", json={"code": totp(secret)})
check("totp disable", r.status_code == 200, r.text)
# password change round trip
r = admin.post("/api/auth/change-password", json={"currentPassword": "password123", "newPassword": "password999"})
check("change password", r.status_code == 200, r.text)
admin.post("/api/auth/logout")
check("old password rejected", admin.post(BASE + "/api/auth/login", json={"email": "admin@example.com", "password": "password123"}).status_code == 401)
check("new password works", admin.post(BASE + "/api/auth/login", json={"email": "admin@example.com", "password": "password999"}).status_code == 200)
admin.post("/api/auth/change-password", json={"currentPassword": "password999", "newPassword": "password123"})
check("logout-all invalidates sessions", admin.post("/api/auth/logout-all").status_code == 200
      and admin.get("/api/auth/me").status_code == 401)
check("login after logout-all", admin.post(BASE + "/api/auth/login", json={"email": "admin@example.com", "password": "password123"}).status_code == 200)
check("forgot-password generic response", requests.post(BASE + "/api/auth/forgot-password", json={"email": "admin@example.com"}).status_code == 200)
check("bad reset token rejected", requests.post(BASE + "/api/auth/reset-password", json={"token": "x" * 40, "password": "password123"}).status_code == 400)

print("── waiting for scheduler (scheduled send + sequence) ──────────────")
time.sleep(35)
check("scheduled send delivered", (scalar("SELECT COUNT(*) FROM email_logs WHERE subject=?", ("E2E scheduled",)) or 0) >= 1)
status = scalar("SELECT status FROM sequence_enrollments WHERE sequence_id=?", (seq_id,))
check("sequence completed", status == "completed", status)
check("sequence step 1 sent", (scalar("SELECT COUNT(*) FROM email_logs WHERE subject=?", ("E2E Step 1",)) or 0) >= 1)
check("sequence step 2 sent", (scalar("SELECT COUNT(*) FROM email_logs WHERE subject=?", ("E2E Step 2",)) or 0) >= 1)
check("sequence delete", admin.delete(f"/api/inbox/sequences/{seq_id}").status_code == 200)

passed = sum(1 for _, ok, _ in results if ok)
failed = [(n, d) for n, ok, d in results if not ok]
print(f"\n=== {passed}/{len(results)} checks passed, {len(failed)} failed ===")
for name, detail in failed:
    print(f"FAILED: {name} :: {str(detail)[:300]}")
hook_server.shutdown()
raise SystemExit(1 if failed else 0)
