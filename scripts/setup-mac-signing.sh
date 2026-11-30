#!/usr/bin/env bash
# Stores the Apple signing details as GitHub repository secrets, so the
# Release workflow can sign and notarize the Mac app.
#
# Run it yourself, on your Mac:   ./scripts/setup-mac-signing.sh
#
# You need:
#   1. A "Developer ID Application" certificate exported from Keychain
#      Access as a .p12 file (with its private key) and a password.
#   2. An app-specific password from https://account.apple.com
#   3. The GitHub CLI, signed in:  brew install gh && gh auth login
#
# Nothing is written to disk or printed. Each value goes straight from
# this script to GitHub, which stores it encrypted.
set -euo pipefail

say() { printf '%s\n' "$*"; }
fail() { printf 'Error: %s\n' "$*" >&2; exit 1; }

command -v gh >/dev/null 2>&1 || fail "The GitHub CLI is not installed. Run: brew install gh"
command -v openssl >/dev/null 2>&1 || fail "openssl is not installed."
gh auth status >/dev/null 2>&1 || fail "The GitHub CLI is not signed in. Run: gh auth login"

repo="${1:-}"
if [ -z "$repo" ]; then
  repo="$(gh repo view --json nameWithOwner --jq .nameWithOwner 2>/dev/null || true)"
fi
[ -n "$repo" ] || fail "Could not tell which repository this is. Run: $0 owner/name"
say "Repository: $repo"
say

read -r -p "Path to the .p12 file (you can drag it into this window): " p12
# Dragging a file in adds quotes or backslashes; remove them.
p12="${p12%\"}"; p12="${p12#\"}"; p12="${p12%\'}"; p12="${p12#\'}"
p12="${p12//\\ / }"
p12="${p12%"${p12##*[![:space:]]}"}"
[ -f "$p12" ] || fail "No file at: $p12"

read -r -s -p "Password for the .p12 file: " cert_password; say
export SWITCHBOARD_P12_PASSWORD="$cert_password"

read_name() {
  "$@" pkcs12 -in "$p12" -passin env:SWITCHBOARD_P12_PASSWORD -nokeys -clcerts 2>/dev/null \
    | "$1" x509 -noout -subject -nameopt multiline 2>/dev/null \
    | sed -n 's/^ *commonName *= *//p' | head -n 1
}
identity="$(read_name openssl)"
[ -n "$identity" ] || identity="$(read_name openssl -legacy)"
[ -n "$identity" ] || fail "Could not open the .p12 file. Check the password and try again."
say "Certificate: $identity"
case "$identity" in
  "Developer ID Application:"*) ;;
  *)
    say
    say "This is not a 'Developer ID Application' certificate, so it cannot sign"
    say "apps that are shared outside the App Store."
    read -r -p "Continue anyway? [y/N] " answer
    [ "$answer" = "y" ] || [ "$answer" = "Y" ] || exit 1
    ;;
esac

# The Team ID is the code in brackets at the end of the certificate name.
guess="$(printf '%s' "$identity" | sed -n 's/.*(\([A-Z0-9]\{10\}\))$/\1/p')"
say
read -r -p "Apple account email: " apple_id
[ -n "$apple_id" ] || fail "The Apple account email is required."
read -r -s -p "App-specific password (not your normal Apple password): " apple_password; say
[ -n "$apple_password" ] || fail "The app-specific password is required."
read -r -p "Team ID [${guess:-none found}]: " team_id
team_id="${team_id:-$guess}"
[ -n "$team_id" ] || fail "The Team ID is required."

say
say "Saving 6 secrets to $repo ..."
# Values are piped in, never passed as arguments, so they do not show up in
# the process list or your shell history.
openssl base64 -A -in "$p12" | gh secret set APPLE_CERTIFICATE --repo "$repo"
printf '%s' "$cert_password" | gh secret set APPLE_CERTIFICATE_PASSWORD --repo "$repo"
printf '%s' "$identity" | gh secret set APPLE_SIGNING_IDENTITY --repo "$repo"
printf '%s' "$apple_id" | gh secret set APPLE_ID --repo "$repo"
printf '%s' "$apple_password" | gh secret set APPLE_PASSWORD --repo "$repo"
printf '%s' "$team_id" | gh secret set APPLE_TEAM_ID --repo "$repo"
unset SWITCHBOARD_P12_PASSWORD cert_password apple_password

say
say "Done. Next: on GitHub, open Actions > Release > Run workflow."
say "You can delete the .p12 file now if you have another copy in Keychain."
