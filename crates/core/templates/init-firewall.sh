#!/usr/bin/env bash
# Outbound allowlist for a Claude Code dev container.
#
# Runs as root at container start. Everything leaving the container is
# rejected unless the destination is listed in allowed-domains.txt.
# Re-run it (sudo /usr/local/bin/switchboard-firewall.sh) to refresh addresses.
set -euo pipefail

DOMAINS_FILE="${1:-/etc/switchboard/allowed-domains.txt}"
SET_NAME="switchboard-allowed"
SET_NEXT="switchboard-next"

if [ "$(id -u)" -ne 0 ]; then
  echo "init-firewall: must run as root" >&2
  exit 1
fi
if [ ! -r "$DOMAINS_FILE" ]; then
  echo "init-firewall: cannot read $DOMAINS_FILE" >&2
  exit 1
fi

# Build the new address set first, while name lookups still work, so a
# failure here leaves any existing rules untouched.
ipset create "$SET_NEXT" hash:ip -exist
ipset flush "$SET_NEXT"

resolved=0
while IFS= read -r line || [ -n "$line" ]; do
  domain="${line%%#*}"
  domain="$(printf '%s' "$domain" | tr -d '[:space:]')"
  [ -z "$domain" ] && continue
  if ! printf '%s' "$domain" | grep -Eq '^[A-Za-z0-9]([A-Za-z0-9.-]*[A-Za-z0-9])?$'; then
    echo "init-firewall: skipping invalid entry: $domain" >&2
    continue
  fi
  found=0
  while IFS= read -r ip; do
    if printf '%s' "$ip" | grep -Eq '^[0-9]{1,3}(\.[0-9]{1,3}){3}$'; then
      ipset add "$SET_NEXT" "$ip" -exist
      found=1
    fi
  done < <(dig +short +time=3 +tries=2 A "$domain" || true)
  if [ "$found" -eq 1 ]; then
    resolved=$((resolved + 1))
  else
    echo "init-firewall: warning: could not resolve $domain" >&2
  fi
done < "$DOMAINS_FILE"

if [ "$resolved" -eq 0 ]; then
  echo "init-firewall: no domain resolved; leaving the firewall unchanged" >&2
  ipset destroy "$SET_NEXT"
  exit 1
fi

ipset create "$SET_NAME" hash:ip -exist
ipset swap "$SET_NEXT" "$SET_NAME"
ipset destroy "$SET_NEXT"

# Only the filter table's OUTPUT chain is touched. Docker's own NAT rules,
# which make its built-in DNS work, are left alone.
iptables -F OUTPUT
iptables -A OUTPUT -o lo -j ACCEPT
iptables -A OUTPUT -m conntrack --ctstate ESTABLISHED,RELATED -j ACCEPT

# DNS only to the resolvers this container is configured with. Open DNS to
# any server would be an easy way to carry data out.
while read -r key value _; do
  if [ "$key" = "nameserver" ] && printf '%s' "$value" | grep -Eq '^[0-9]{1,3}(\.[0-9]{1,3}){3}$'; then
    iptables -A OUTPUT -p udp -d "$value" --dport 53 -j ACCEPT
    iptables -A OUTPUT -p tcp -d "$value" --dport 53 -j ACCEPT
  fi
done < /etc/resolv.conf

iptables -A OUTPUT -m set --match-set "$SET_NAME" dst -j ACCEPT
# Reject instead of drop so blocked requests fail at once and do not hang.
iptables -A OUTPUT -j REJECT --reject-with icmp-admin-prohibited
iptables -P OUTPUT DROP

# IPv6 is not allowlisted, so close it apart from loopback.
if command -v ip6tables >/dev/null 2>&1; then
  ip6tables -F OUTPUT 2>/dev/null || true
  ip6tables -A OUTPUT -o lo -j ACCEPT 2>/dev/null || true
  ip6tables -A OUTPUT -j REJECT 2>/dev/null || true
  ip6tables -P OUTPUT DROP 2>/dev/null || true
fi

# Self-check: a host that is not on the list must be unreachable.
if curl --silent --output /dev/null --connect-timeout 4 --ipv4 https://example.com; then
  echo "init-firewall: FAILED - example.com is reachable, the firewall is not working" >&2
  exit 1
fi

echo "init-firewall: active, $resolved domain(s) allowed"
