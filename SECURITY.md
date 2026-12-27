# Security

Version 0.1.x is an early platform for building and testing virtual appliances.
It is not a hardened operating system or a ready-to-deploy firewall.

The guest's local console runs as root. There is no built-in authentication or
remote management web interface. Service control is a root-only Unix socket.
Do not expose a guest console or an application's unauthenticated control API
to an untrusted network. Authors are responsible for application access control.

Only install backends from trusted publishers: a backend contains executable
build scripts. Downloads use HTTPS, SHA-256 verification and project pins.
A checksum served by the same publisher is not an independent publisher
signature. Local ISO signatures are a separate feature.

For a suspected vulnerability, use GitHub's private vulnerability reporting
on https://github.com/NameOfShadow/appliance-rs/security/advisories/new after
the maintainer enables it. Do not put credentials or exploit details in public
issues. Until private reporting is enabled, open an issue asking for a private
contact without disclosing sensitive details. Security fixes are provided on
a best-effort basis for the latest 0.1.x release.
