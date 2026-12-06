# Trust: the fields and what they mean

The server computes one `trust` value per inbound message. It is a description
of the evidence the service has about the sender, and nothing else. It is not
permission, not a capability, and not a policy.

## Values and precedence

Highest first:

| Value | Computed when | What it describes |
| --- | --- | --- |
| `trusted` | the sender matches a `trusted_senders` row for this inbox | the inbox owner declared this sender |
| `internal` | the sender's domain is hosted by this instance | another mailbox on this instance |
| `suspicious` | unauthenticated **and** `spam_score >= 3` | unproven identity plus bulk-mail signals |
| `unauthenticated` | `dmarc` is `fail` or `softfail`, and nothing above applies | the domain is not proven to have sent it |
| `known` | this inbox has sent to the sender before | prior correspondence from this mailbox |
| `unknown` | none of the above | the service has no evidence either way |

`trust_reason` is `declared`, `internal_domain`, `prior_correspondence`, or
`null`.

Authentication failure outranks history: "this address was fine before" is not
evidence about this message. A declaration outranks both because it is the
owner's own statement. It is still only a statement about identity — a declared
sender can send you anything, and a declaration cannot be made by a message.

## What each value implies about the service

Nothing. A `trusted` message gets no extra rights: it cannot bypass spam
scoring, cannot reach a thread the user cannot reach, and does not make
`/api/inbox/compose` accept a `from` address the user does not own. A
`suspicious` message is stored and served like any other. `trust` changes one
string in the response.

## Authentication fields

`spf`, `dkim` and `dmarc` come from the **topmost** `Authentication-Results`
header (the one closest to this instance), lowercased. `null` means the header
was absent — no evidence — and is not the same as `fail`.

Forwarding breaks SPF by design. Mailing lists break the DKIM body hash. Many
small senders publish no DMARC at all. That is why the service reports these as
tokens and labels a message `unauthenticated` rather than rejecting it, and why
`spam_score` is stored rather than enforced: the only enforcement point is the
inbound Worker's `SPAM_REJECT_SCORE`, which is off by default.

## Declarations are per inbox

A declaration for `agent@a.example` does not affect `support@a.example`, does
not work in the other direction, and does not exist on another instance. Any
member of the inbox can add or remove one. `include_subdomains` is off by
default, because a subdomain may be delegated to someone else.

`listInboxes()` returns the row ids that `trustedSenders`, `addTrustedSender`
and `removeTrustedSender` take.
