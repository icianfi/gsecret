# Changelog

Notable changes per release. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.0] - 2026-12-25

### Added

- A notice when a newer release exists: `↑ vX.Y.Z` in yellow in the TUI header, and one
  line on stderr after a command run in a terminal. The check runs in the background at
  most once a day; `GSECRET_NO_UPDATE_CHECK=1` turns it off.
- `gsecret update` installs the latest release over the running binary, checked against
  its `.sha256` and, when `gh` is logged in, its build attestation;
  `gsecret update --check` only reports.

## [0.2.1] - 2026-12-24

### Added

- A landing page at https://icianfi.github.io/gsecret, deployed from `site/` by the
  Pages workflow.

### Fixed

- A value revealed in the TUI stayed on screen after its version was disabled, with `x`
  or by a publish. It is now hidden as soon as its version is no longer ENABLED.

## [0.2.0] - 2026-12-18

### Added

- `gsecret demo`: the TUI, and `list`, `versions`, `get` and `set`, on a made-up project
  held in memory. No GCP, gcloud, config file or network.
- Demo GIFs in the README and the docs, recorded with VHS from `docs/tapes/`.

## [0.1.0] - 2026-12-13

### Added

- TUI with the list of secrets, their versions and the masked value, which hides itself
  after 30 s.
- Full-screen view of the value with scrolling and search (`v`, `/`, `n` / `N`).
- Editing in `$EDITOR`, with a coloured diff of the changed lines (and two lines of
  context) that asks for confirmation before publishing.
- A footer that shows only the keys that act in the current state, and symbols for the
  version states (`●` enabled, `○` disabled, `✗` destroyed).
- CLI: `account`, `list`, `versions`, `get` and `set` (which publishes and disables the
  older versions unless `--keep-previous` is given); `list`, `versions` and `set` accept
  `--json`.
- Authentication through the `gcloud` session (`--configuration`), with no credentials
  of its own.

### Security

- `GSECRET_SECRETMANAGER_URL` exists only in debug builds; the release binary cannot
  send the token to another URL.
- TLS uses rustls with the aws-lc-rs provider, so the connection to Secret Manager uses
  post-quantum key exchange (X25519MLKEM768).
