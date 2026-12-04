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

test("rejects at the threshold and never calls the app", async () => {
  const io = captureFetch();
  try {
    const message = fakeMessage({ score: 5 });
    await worker.email(message, ENV);
    assert.equal(io.calls.length, 0);
    assert.equal(message.rejected, "Spam detected");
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

test("rejects oversized messages without reading them", async () => {
  const io = captureFetch();
  try {
    const message = fakeMessage({ rawSize: 25 * 1024 * 1024 + 1 });
    await worker.email(message, ENV);
    assert.equal(io.calls.length, 0);
    assert.equal(message.rejected, "Message exceeds 25 MiB");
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

test("throws on a 5xx so the sender retries", async () => {
  const io = captureFetch(503);
  try {
    await assert.rejects(() => worker.email(fakeMessage(), ENV), /inbound failed: 503/);
  } finally {
    io.restore();
  }
});

test("rejects when the relay is not configured", async () => {
  const io = captureFetch();
  try {
    const message = fakeMessage();
    await worker.email(message, {});
    assert.equal(io.calls.length, 0);
    assert.equal(message.rejected, "EmailFlare inbound is not configured");
  } finally {
    io.restore();
  }
});
