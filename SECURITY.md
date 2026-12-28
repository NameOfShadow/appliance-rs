# Security

Appliance RS creates self-contained Linux virtual appliances. It is not a
production security certification or a ready-to-deploy firewall.

## Guest access

In the 0.3 candidate, new guest consoles require authentication, root and
service account credentials are locked by default, and the initial login
account is explicitly enrolled from a trusted console. Local runtime access
uses kernel peer credentials. The opt-in development exec channel runs under
an unprivileged guest identity and is absent on normal boots. Use it only
for trusted development projects. See [guest access](docs/guest-access.md)
and [development exec](docs/development-exec.md).

The guest does not expose a default remote management service. Authors are
responsible for application authentication, network exposure, TLS, firewall
rules, backups, updates and recovery. Do not put secrets in build manifests
or generated images. Keep credential material out of service logs.

## Backend trust

Only install backends from trusted publishers: a backend contains executable
build scripts. Downloads use HTTPS, SHA-256 verification and project pins.
A checksum served by the same publisher is not an independent publisher
signature. Local ISO signatures are separate.

## Reporting vulnerabilities

Use GitHub's [private vulnerability reporting](https://github.com/NameOfShadow/appliance-rs/security/advisories/new)
if enabled. Otherwise, open an issue asking for a private contact without
disclosing exploit details, credentials or sensitive logs. Security fixes are
provided on a best-effort basis for the latest released version.
