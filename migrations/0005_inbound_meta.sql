-- Inbound metadata supplied by the mail front-end (Cloudflare Worker or SMTP
-- relay). `spam_score` is nullable because not every relay computes one.
ALTER TABLE inbox_emails ADD COLUMN spam_score REAL;
