import assert from "node:assert/strict";
import test from "node:test";

import worker from "../src/index.js";

const ENV = {
  EMAILFLARE_INBOUND_URL: "https://mail.example.com/api/inbound",
  EMAILFLARE_INBOUND_SECRET: "s3cret",
};

const RAW = "From: alice@example.com\r\nTo: someone-else@example.com\r\n\r\nhello";

function fakeMessage({ raw = RAW, to = "agent@mail.example.com", score, rawSize } = {}) {
  return {
    to,
    rawSize: rawSize ?? new TextEncoder().encode(raw).byteLength,
    raw: new Response(raw).body,
    rejected: null,
    setReject(reason) {
      this.rejected = reason;
    },
    headers: {
      get(name) {
        if (name.toLowerCase() === "x-cf-spamh-score" && score !== undefined) {
          return String(score);
        }
        return null;
      },
    },
  };
}

function captureFetch(status = 200) {
  const calls = [];
  const original = globalThis.fetch;
  globalThis.fetch = async (url, init) => {
    calls.push({ url, init });
    return { ok: status >= 200 && status < 300, status };
  };
  return { calls, restore: () => (globalThis.fetch = original) };
}

test("forwards the raw body with the envelope recipient and spam score", async () => {
  const io = captureFetch();
  try {
    const message = fakeMessage({ score: 1.5 });
    await worker.email(message, ENV);

    assert.equal(io.calls.length, 1);
    const [{ url, init }] = io.calls;
    assert.equal(url, ENV.EMAILFLARE_INBOUND_URL);
    assert.equal(init.method, "POST");
    assert.equal(init.headers["content-type"], "message/rfc822");
    assert.equal(init.headers["x-emailflare-secret"], "s3cret");
    assert.equal(init.headers["x-emailflare-rcpt"], "agent@mail.example.com");
    assert.equal(init.headers["x-emailflare-spam-score"], "1.5");
    assert.equal(new TextDecoder().decode(init.body), RAW);
    assert.equal(message.rejected, null);
  } finally {
    io.restore();
  }
});

test("omits the score header when Cloudflare did not score the message", async () => {
  const io = captureFetch();
  try {
    await worker.email(fakeMessage(), ENV);
    assert.equal("x-emailflare-spam-score" in io.calls[0].init.headers, false);
  } finally {
    io.restore();
  }
});

test("rejects at the threshold and never calls the app", async (t) => {
  const log = t.mock.method(console, "error", () => {});
  const io = captureFetch();
  try {
    const message = fakeMessage({ score: 5 });
    await worker.email(message, ENV);
    assert.equal(io.calls.length, 0);
    assert.equal(message.rejected, "Spam detected");
    assert.equal(log.mock.callCount(), 0);
  } finally {
    io.restore();
  }
});

test("forwards below the threshold", async () => {
  const io = captureFetch();
  try {
    const message = fakeMessage({ score: 4.9 });
    await worker.email(message, ENV);
    assert.equal(io.calls.length, 1);
    assert.equal(message.rejected, null);
  } finally {
    io.restore();
  }
});

test("a threshold of 0 disables the spam gate", async () => {
  const io = captureFetch();
  try {
    const message = fakeMessage({ score: 5 });
    await worker.email(message, { ...ENV, SPAM_REJECT_SCORE: "0" });
    assert.equal(io.calls.length, 1);
    assert.equal(message.rejected, null);
  } finally {
    io.restore();
  }
});

test("rejects oversized messages without reading them", async (t) => {
  const log = t.mock.method(console, "error", () => {});
  const io = captureFetch();
  try {
    const message = fakeMessage({ rawSize: 25 * 1024 * 1024 + 1 });
    await worker.email(message, ENV);
    assert.equal(io.calls.length, 0);
    assert.equal(message.rejected, "Message exceeds 25 MiB");
    assert.equal(log.mock.callCount(), 0);
  } finally {
    io.restore();
  }
});

test("bounces on a 4xx instead of retrying forever", async () => {
  const io = captureFetch(401);
  try {
    const message = fakeMessage();
    await worker.email(message, ENV);
    assert.match(message.rejected, /rejected the message \(401\)/);
  } finally {
    io.restore();
  }
});

test("throws on a 5xx so the sender retries", async (t) => {
  const log = t.mock.method(console, "error", () => {});
  const io = captureFetch(503);
  try {
    await assert.rejects(() => worker.email(fakeMessage(), ENV), /inbound failed: 503/);
    assert.deepEqual(log.mock.calls.map(c => c.arguments), [
      ["internal failure operation=inbound_mail class=upstream_failure"],
    ]);
  } finally {
    io.restore();
  }
});

test("rejects when the relay is not configured", async (t) => {
  const log = t.mock.method(console, "error", () => {});
  const io = captureFetch();
  try {
    const message = fakeMessage();
    await worker.email(message, {});
    assert.equal(io.calls.length, 0);
    assert.equal(message.rejected, "EmailFlare inbound is not configured");
    assert.deepEqual(log.mock.calls.map(c => c.arguments), [
      ["internal failure operation=inbound_mail class=missing_binding"],
    ]);
  } finally {
    io.restore();
  }
});

test("only the app's confirmed authentication mismatch reports a 4xx", async (t) => {
  const log = t.mock.method(console, "error", () => {});
  const responses = [
    new Response("sentinel", { status: 401 }),
    Response.json({ error: "Unknown inbox" }, { status: 404 }),
    Response.json({ error: "Other rejection" }, { status: 401 }),
    Response.json({ error: "Invalid inbound secret" }, { status: 401 }),
  ];
  t.mock.method(globalThis, "fetch", async () => responses.shift());
  for (const status of [401, 404, 401, 401]) {
    const message = fakeMessage();
    await worker.email(message, ENV);
    assert.equal(message.rejected, `EmailFlare rejected the message (${status})`);
    assert.equal(log.mock.callCount(), responses.length === 0 ? 1 : 0);
  }
  assert.deepEqual(log.mock.calls[0].arguments, [
    "internal failure operation=inbound_mail class=auth_mismatch",
  ]);
});

test("transport errors and message read errors retry without revealing details", async (t) => {
  const log = t.mock.method(console, "error", () => {});
  const fetch = t.mock.method(globalThis, "fetch", async () => {
    throw new Error("https://sentinel.invalid?token=sentinel");
  });
  const message = fakeMessage({ raw: "sentinel" });
  await assert.rejects(() => worker.email(message, ENV), {
    message: "EmailFlare inbound transport failed",
  });
  assert.equal(message.rejected, null);
  await assert.rejects(() => worker.email(message, ENV), {
    message: "EmailFlare inbound body unavailable",
  });
  assert.equal(fetch.mock.callCount(), 1);
  assert.equal(message.rejected, null);
  assert.deepEqual(log.mock.calls.map(c => c.arguments), [
    ["internal failure operation=inbound_mail class=transport"],
    ["internal failure operation=inbound_mail class=read_message"],
  ]);
});
