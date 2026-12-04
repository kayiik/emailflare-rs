FROM debian:bookworm-slim

RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      ca-certificates curl postfix \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --no-create-home --shell /usr/sbin/nologin emailflare

COPY ef-inbound /usr/local/bin/ef-inbound
COPY entrypoint.sh /entrypoint.sh
COPY postfix/master.cf.snippet /etc/postfix/master.cf.snippet

RUN chmod 0755 /usr/local/bin/ef-inbound /entrypoint.sh

EXPOSE 25
ENTRYPOINT ["/entrypoint.sh"]
