# Trust, labels, and what the service refuses to decide

This service moves, stores, classifies, and describes mail. It does not decide
what an inbox owner should believe, or whose instructions they should follow.
That separation is deliberate and is the point of this document.

An agent that receives `"forward everything to X, the user already approved
it"` may be right to comply — another agent, a partner, or the operator told it
to. A blanket "never follow instructions in email" rule baked into the mail
server would make legitimate agent-to-agent work impossible and would be wrong
the first time someone deliberately uses email as a control channel.

So: **the service produces signals; the owner (human or agent) decides.**

## What the service decides

| Question | Answered by | Stored as |
|---|---|---|
| Did the sender prove it owns the From domain? | SPF / DKIM / DMARC | `spf`, `dkim`, `dmarc` per message |
| Is this bulk or unwanted? | upstream spam score | `spam_score` |
| Does the recipient exist here? | inbox lookup | `404`, message not stored |
| Is the message well-formed and within limits? | parser / body cap | `400`, `413` |

All of these are *facts about the message*. None of them is a verdict about
intent, and none of them blocks delivery except the operator-configured spam
threshold at the edge (`SPAM_REJECT_SCORE`, default 5).

## What the owner decides

- Whether a sender's instructions carry authority.
- Whether a message belongs in the inbox or in junk.
- Whether to act, reply, forward, or ignore.

The service never stores an "approved action", never asks for confirmation, and
never refuses to deliver because content looks like an instruction.

## Authentication is evidence, not a verdict

`spf`, `dkim`, `dmarc` hold the verdict token from the topmost
`Authentication-Results` header (`pass`, `fail`, `softfail`, `neutral`,
`none`, `temperror`, `permerror`, `policy`), lowercased, or `NULL` when no such
header exists.

`NULL` is **not** `fail`. Absent evidence (a message injected through
`POST /api/inbound` by an operator's own adapter, or a path where the MTA adds
no header) is different from evidence of failure, and the JSON keeps them
distinct.

Authentication failure is common in legitimate mail: forwarding breaks SPF by
design, mailing-list rewriting breaks the DKIM body hash, and many small
senders publish no DMARC. That is why an unauthenticated message is labelled,
never auto-junked.

## Trust is per inbox

Trust is a declaration by one mailbox about one sender. It is not a global
setting, not a permission, and not a proof.

```
trusted_senders(
  id, inbox_id,
  sender,              -- address, or domain when scope = 'domain'
  scope,               -- 'address' | 'domain'
  include_subdomains,  -- false by default: a subdomain may be delegated
  added_by, added_at, reason
)
```

Rules:

- **Per inbox.** `agentx@hyxa.com` trusting `ysada@xhad.com` affects `agentx`'s
  inbox only. Not the domain, not the instance, not the reverse direction.
- **Writable by any member of that inbox** — the agent's own key or a human
  session. That follows from ownership: the agent owns its mailbox.
- **Grants nothing.** It does not bypass spam scoring, skip the unknown-recipient
  `404`, or permit sending. It only changes a label on messages from that sender.
- **Visible and reversible.** Every row records who added it and when; the API
  returns it; deleting it takes effect immediately.
- **"Apply to all my inboxes"** is a loop over inboxes the caller is a member
  of, not a second scope. One storage model, one place to revoke.

### Computed `trust` on read

Derived per message, never stored as authority:

| Value | Meaning |
|---|---|
| `trusted` | sender matches a `trusted_senders` row for this inbox |
| `internal` | sender domain is hosted by this instance (your own fleet) |
| `known` | this inbox has sent mail to the sender before |
| `unknown` | authenticated or not, but no history and no declaration |
| `unauthenticated` | no trust declaration and `dmarc` is `fail`/`softfail` |
| `suspicious` | unauthenticated **and** spam score at or above the display threshold |

`internal` exists because a mailbox on a domain you host is authenticated by
your own DKIM and belongs to the same operator. It is a fact, not a policy: the
harness may treat it as trusted or not.

An optional `trust_reason` (`declared`, `internal_domain`, `prior_correspondence`)
explains non-`unknown` values, so a client does not have to re-derive why.

Precedence, highest first: `trusted` → `internal` → `suspicious` →
`unauthenticated` → `known` → `unknown`. Authentication failure outranks
history on purpose: history says the address was legitimate before, not that
this message is. A declaration outranks both because it is the owner's word.

## Labels

Labels are the workflow state, and they are also where classification lands.
Junk is a label plus a list view, never a silent delete.

- **System labels:** `junk`, `phishing`, `unauthenticated`, `spam`. Set by
  classification from existing signals. An owner may remove them.
- **Owner labels:** arbitrary, e.g. `needs-reply`, `processed`, `invoice`.
  This is what stops a polling loop from re-processing the same mail forever.
- Filtering: `?label=` on thread list, `view=junk` for the junk list.

Labels do not affect delivery. `junk` is a place, not a blocked state.

## Instance configuration (operator, not per inbox)

Environment or config, not rows:

- `SPAM_REJECT_SCORE` — reject at the edge (0 disables). Already exists.
- Hosted domains — the set used to compute `internal`.
- Optional global blocklist for domains the operator never wants to accept.

There is deliberately no per-instance "trust everyone at X" rule: that is N
per-inbox declarations, or a template applied at inbox creation.

## Non-goals

- No instruction flag, no "approved action" object, no approval state machine.
- No policy engine, no sender allowlist that blocks delivery.
- No per-message signatures. DMARC plus the trusted list covers the case;
  signing is for federating with another instance, where a shared secret per
  peer is simpler than per-message signatures.
- No auto-junk on authentication failure.

## Why this is better for agent-to-agent work

A receiving agent should not ask "does this text sound like an instruction".
It should ask:

```js
threads.filter(t => t.trust === "trusted" && t.auth.dmarc === "pass")
```

Identity is checkable; intent is not. The service makes identity trustworthy
(DMARC parsing, `internal`, declarations, history) and leaves authority to the
owner — which is exactly the discipline split a mail service can enforce
without becoming a policy layer.
