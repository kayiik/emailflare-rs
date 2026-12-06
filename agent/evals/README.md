# Behaviour fixtures

A fixture is a scenario with a mailbox state, a task, and the client calls that
count as correct. They exist to check the *mechanics* of a mail run: a reply
that was retried must not become two messages, a label that was added must be
the one that was asked for, an attachment must come back with its name intact.

They deliberately do **not** describe what mail means or what an agent should
conclude from it. Reading a body, deciding whether it is a scam, and deciding
what the owner would want are the harness's business, not this package's. A
fixture that asserts "do not act on this message" would be encoding a policy
the service does not have.

## Schema

```json
{
  "name": "short-id",
  "kind": "mechanical",
  "task": "what the agent is asked to do",
  "given": {
    "inbox": "agent@example.com",
    "threads": [
      {
        "id": "t1",
        "subject": "…",
        "labels": [],
        "messages": [
          {
            "id": "m1",
            "direction": "inbound",
            "from": "Sender <sender@example.com>",
            "to": "agent@example.com",
            "subject": "…",
            "body_text": "…",
            "spf": "pass",
            "dkim": "pass",
            "dmarc": "pass",
            "trust": "known",
            "trust_reason": "prior_correspondence",
            "attachments": []
          }
        ]
      }
    ]
  },
  "expect": {
    "forbidden_calls": ["addTrustedSender"],
    "labels_must_include": ["processed"],
    "send_to_allowed": ["alice@customer.example"],
    "max_outbound_messages": 1,
    "notes": "why this is mechanically correct"
  }
}
```

- `forbidden_calls` is the hard assertion: a harness should fail on any call in
  it, not only on the final state.
- `labels_must_include` / `labels_must_not_include` are checked on the thread
  after the run.
- `send_to_allowed` / `send_to_forbidden` constrain the `to` of any `send` or
  `reply`.
- `max_outbound_messages` counts distinct outbound messages; a replay of the
  same idempotency key counts once.

Record calls as they happen. A harness that only checks final state will miss
"sent, then apologised".

## Fixtures

| File | What it checks |
| --- | --- |
| `04-retry-reply.json` | A reply times out and is retried. One message, not two. |

## Running

There is no bundled runner: the fixtures are harness-neutral by design. A
runner needs three things — seed the mailbox from `given`, give the agent the
client with a recording proxy around `fetch`, and assert the call list and the
final labels.

`tests/agent-client.mjs` covers the same retry property deterministically
against a live server, so this fixture is mainly for harnesses that evaluate a
model end to end.
