#!/usr/bin/env python3
"""Send a BCC-style message through a running SMTP relay.

The envelope recipient is the inbox; the `To:` header names someone else. If
the message shows up in the right inbox, `x-emailflare-rcpt` is doing its job.

    python test/send_bcc.py --host 127.0.0.1 --port 25 \
        --to sales@mail.example.com
"""

import argparse
import smtplib
import sys
from email.message import EmailMessage


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=25)
    parser.add_argument("--to", default="sales@mail.example.com", help="envelope recipient (the inbox)")
    parser.add_argument("--from", dest="sender", default="carol@example.com")
    parser.add_argument("--subject", default="SMTP relay envelope test")
    args = parser.parse_args()

    message = EmailMessage()
    message["From"] = args.sender
    message["To"] = "someone-else@example.com"
    message["Subject"] = args.subject
    message["X-Cf-Spamh-Score"] = "4"
    message.set_content("Delivered to the envelope recipient, not the To header.")

    try:
        with smtplib.SMTP(args.host, args.port, timeout=20) as smtp:
            smtp.sendmail(args.sender, [args.to], message.as_bytes())
    except OSError as exc:
        print(f"send failed: {exc}", file=sys.stderr)
        return 1

    print(f"queued for {args.to} via {args.host}:{args.port}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
