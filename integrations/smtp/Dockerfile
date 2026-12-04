FROM debian:bookworm-slim

RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      ca-certificates curl postfix \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --no-create-home --shell /usr/sbin/nologin emailflare

COPY ef-inbound /usr/local/bin/ef-inbound
COPY entrypoint.sh /entrypoint.sh
COPY postfix/master.cf.snippet /etc/postfix/master.cf.snippet

# .gitattributes keeps these LF, but a file copied from a Windows share arrives
# with CRLF and `/entrypoint.sh` then fails to exec at container start.
RUN sed -i 's/\r$//' /usr/local/bin/ef-inbound /entrypoint.sh \
      /etc/postfix/master.cf.snippet \
 && chmod 0755 /usr/local/bin/ef-inbound /entrypoint.sh

EXPOSE 25
ENTRYPOINT ["/entrypoint.sh"]
