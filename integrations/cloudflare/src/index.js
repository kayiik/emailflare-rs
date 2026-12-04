/**
 * Cloudflare Email Routing -> EmailFlare `POST /api/inbound`.
 *
 * Deliberately dumb: it moves bytes, tags the envelope recipient, applies one
 * spam threshold, and gets out of the way. All mail logic lives in the app.
 *
 * Environment:
 *   EMAILFLARE_INBOUND_URL     e.g. https://mail.example.com/api/inbound
 *   EMAILFLARE_INBOUND_SECRET  must match the app's INBOUND_SECRET
 *   SPAM_REJECT_SCORE          reject at/above this score (0-5, default 5; 0 disables)
 */

const MAX_BYTES = 25 * 1024 * 1024;
const DEFAULT_SPAM_REJECT_SCORE = 5;

export default {
  async email(message, env) {
    const url = env.EMAILFLARE_INBOUND_URL;
    const secret = env.EMAILFLARE_INBOUND_SECRET;
    if (!url || !secret) {
      // Never drop silently: a misconfigured relay should bounce, not vanish.
      message.setReject("EmailFlare inbound is not configured");
      return;
    }

    if (typeof message.rawSize === "number" && message.rawSize > MAX_BYTES) {
      message.setReject("Message exceeds 25 MiB");
      return;
    }

    const rawScore = message.headers.get("x-cf-spamh-score");
    const score = rawScore === null ? Number.NaN : Number.parseFloat(rawScore);
    const configured = Number.parseFloat(env.SPAM_REJECT_SCORE ?? "");
    const threshold = Number.isFinite(configured)
      ? configured
      : DEFAULT_SPAM_REJECT_SCORE;

    if (threshold > 0 && Number.isFinite(score) && score >= threshold) {
      message.setReject("Spam detected");
      return;
    }

    const headers = {
      "content-type": "message/rfc822",
      "x-emailflare-secret": secret,
    };
    if (message.to) {
      headers["x-emailflare-rcpt"] = message.to;
    }
    if (Number.isFinite(score)) {
      headers["x-emailflare-spam-score"] = String(score);
    }

    const body = await new Response(message.raw).arrayBuffer();
    const response = await fetch(url, { method: "POST", headers, body });

    if (response.ok) {
      return;
    }

    // 4xx is a permanent rejection (bad secret, unknown inbox): bounce now.
    // 5xx is our own fault: throw so Cloudflare fails the SMTP transaction and
    // the sender retries instead of the message being lost.
    if (response.status >= 400 && response.status < 500) {
      message.setReject(`EmailFlare rejected the message (${response.status})`);
      return;
    }
    throw new Error(`EmailFlare inbound failed: ${response.status}`);
  },
};
