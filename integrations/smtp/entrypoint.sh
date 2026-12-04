#!/bin/sh
# Minimal MX: Postfix accepts SMTP for one domain and pipes every recipient to
# the EmailFlare inbound webhook. TLS is enabled when certificates are mounted.
set -eu

: "${EMAILFLARE_INBOUND_URL:?EMAILFLARE_INBOUND_URL is required}"
: "${EMAILFLARE_INBOUND_SECRET:?EMAILFLARE_INBOUND_SECRET is required}"
: "${MAIL_DOMAIN:?MAIL_DOMAIN is required}"

install -d -m 0750 -o emailflare -g emailflare /etc/emailflare
umask 077
printf 'EMAILFLARE_INBOUND_URL=%s\nEMAILFLARE_INBOUND_SECRET=%s\n' \
  "$EMAILFLARE_INBOUND_URL" "$EMAILFLARE_INBOUND_SECRET" \
  >/etc/emailflare/inbound.env
chown emailflare:emailflare /etc/emailflare/inbound.env

if ! grep -q '^emailflare[[:space:]]' /etc/postfix/master.cf; then
  cat /etc/postfix/master.cf.snippet >>/etc/postfix/master.cf
fi

# Postfix logs to syslog by default; containers have none. Send to stdout so
# `docker logs` shows SMTP errors instead of an empty stream.
postconf -e "maillog_file=/dev/stdout"
# The Debian package chroots smtpd; the chroot is not populated in a minimal
# image, so smtpd accepts the TCP connection and then dies.
postconf -F '*/*/chroot = n'

postconf -e "myhostname=${MAIL_HOSTNAME:-$MAIL_DOMAIN}"
postconf -e "mydomain=$MAIL_DOMAIN"
postconf -e "myorigin=$MAIL_DOMAIN"
postconf -e "inet_interfaces=all"
postconf -e "inet_protocols=ipv4"
postconf -e "mydestination="
# relay_domains accepts every local part; the app decides which inboxes exist.
postconf -e "relay_domains=$MAIL_DOMAIN"
postconf -e "transport_maps=hash:/etc/postfix/transport"
postconf -e "message_size_limit=26214400"

printf '%s\temailflare:\n' "$MAIL_DOMAIN" >/etc/postfix/transport
postmap /etc/postfix/transport

if [ -r /etc/ssl/mail/fullchain.pem ] && [ -r /etc/ssl/mail/privkey.pem ]; then
  postconf -e "smtpd_tls_cert_file=/etc/ssl/mail/fullchain.pem"
  postconf -e "smtpd_tls_key_file=/etc/ssl/mail/privkey.pem"
  postconf -e "smtpd_tls_security_level=may"
  postconf -e "smtpd_use_tls=yes"
fi

exec postfix start-fg
