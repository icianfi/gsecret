<p align="center">
  <img src="docs/logo.svg" alt="gsecret" width="420">
</p>

<p align="center">
  <a href="https://github.com/icianfi/gsecret/releases/latest"><img src="https://img.shields.io/github/v/release/icianfi/gsecret?color=blue" alt="Latest release"></a>
  <a href="https://github.com/icianfi/gsecret/actions/workflows/ci.yml"><img src="https://github.com/icianfi/gsecret/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://www.rust-lang.org"><img src="https://img.shields.io/badge/rust-1.89%2B-orange.svg" alt="Rust 1.89 or newer"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/edition-2024-orange.svg" alt="Rust 2024 edition"></a>
  <a href="SECURITY.md"><img src="https://img.shields.io/badge/security-policy-green.svg" alt="Security policy"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux-lightgrey.svg" alt="Platform: macOS and Linux">
</p>

<p align="center"><a href="https://icianfi.github.io/gsecret">icianfi.github.io/gsecret</a></p>

<p align="center">
  <img src="docs/demo-edit.gif" alt="Editing a secret in the gsecret TUI: one changed line in the diff, confirmed, published as a new version while the old one is disabled" width="820">
</p>

## What gsecret is

GCP Secret Manager from your terminal. Browse the secrets of a project and their
versions, reveal or copy a value, and publish a new version that disables the older
ones, after showing you a diff and asking. No credential is stored and no value ever
reaches an argument, a log or an error message.

One Rust binary with two faces: a TUI for daily use and a CLI for scripts. Both talk to
the Secret Manager API with a token that `gcloud` issues on the spot.

| Part | What you get |
|---|---|
| **TUI** | Secrets on the left, versions on the right, the value below, masked until you ask. A revealed value hides itself after 30 s. Full-screen view with scrolling and search, copy to the clipboard, edit in `$EDITOR` |
| **Publishing** | A new version and, in the same step, every older `ENABLED` version disabled, so only one is live. The TUI shows the changed lines and how many versions will be disabled before you confirm |
| **CLI** | `list`, `versions`, `get` and `set` for scripts, `--json` where a script needs it, stable exit codes and error kinds |
| **Credentials** | None stored. Every token comes from `gcloud auth print-access-token --configuration <cfg>`, per account |
| **The value** | Never in arguments, logs, errors, panics or `--json`. In memory it is zeroed when dropped; on disk only while your editor has it open, then overwritten and deleted ([SECURITY.md](SECURITY.md)) |
| **Accounts** | A name for a gcloud configuration and a project, so `--account prod` is all it takes to switch |

## Install

Needs macOS or Linux and a logged-in `gcloud` ([what GCP needs](docs/gcp.md)). The
install script picks the binary for your machine, checks it and puts it in
`~/.local/bin`, without sudo:

```sh
curl -fsSL https://raw.githubusercontent.com/icianfi/gsecret/main/install.sh | sh
```

gsecret handles secrets, so you may prefer to read the script first:

```sh
curl -fsSLO https://raw.githubusercontent.com/icianfi/gsecret/main/install.sh
less install.sh
sh install.sh                      # or: sh install.sh --version v0.3.0 --dir /usr/local/bin
```

It checks the archive against its `.sha256` and, when `gh` is installed and logged in,
against the build attestation, which proves this repository's release workflow built it.
It refuses to install on any mismatch. A download by hand, Gatekeeper and building from
source: [docs/usage.md](docs/usage.md#install).

### Updating

When a newer release exists, the TUI shows `↑ vX.Y.Z` in yellow in its header and
commands print one line after their output. `gsecret update` installs it, checked the
same way as the install script; `gsecret update --check` only reports.
`GSECRET_NO_UPDATE_CHECK=1` turns the check off
([what it sends](SECURITY.md#calls-outside-google)).

## Quick start

```sh
gsecret demo                              # try the TUI on made-up secrets: no GCP, no login

# An account is a name for a gcloud configuration and a project
gsecret account add dev --configuration dev --project my-project-dev

gsecret                                   # the TUI, on the default account
gsecret versions db-pass                  # the CLI: versions, newest first
DB_PASS=$(gsecret get db-pass)            # a value, byte for byte
printf '%s' 's3cr3t' | gsecret set db-pass  # a new version; the older ones are disabled
```

In the TUI, `Enter` loads a secret's versions, `r` reveals the value, `v` opens it full
screen, `y` copies it and `e` edits it. The footer only lists the keys that do something
right now.

## Where to go

| I want to | Read |
|---|---|
| Try it before setting anything up | [`gsecret demo`](docs/usage.md#the-demo) |
| Check the roles and APIs gsecret needs | [docs/gcp.md](docs/gcp.md) |
| Go from a clean machine to a first secret | [Getting set up](docs/usage.md#getting-set-up) |
| Learn the TUI and its keys | [The TUI](docs/usage.md#the-tui) |
| Find a command, its flags, its output and its exit code | [docs/commands.md](docs/commands.md) |
| Use gsecret in a script | [Scripting](docs/commands.md#scripting) |
| Fix an error from gcloud or Secret Manager | [docs/troubleshooting.md](docs/troubleshooting.md) |
| Know where a value can and cannot appear | [SECURITY.md](SECURITY.md) |
| Learn why it is shaped this way | [docs/decisions.md](docs/decisions.md) |
| Contribute or read the release history | [CONTRIBUTING.md](CONTRIBUTING.md), [CHANGELOG.md](CHANGELOG.md) |

## Safety

What each write changes in GCP. Nothing is ever deleted or destroyed.

| Action | Changes |
|---|---|
| `gsecret set` · `e` in the TUI | Adds a version and disables every other `ENABLED` version of that secret. `--keep-previous` leaves them enabled. The TUI asks first |
| `x` in the TUI | Disables the selected version, after asking. It can be enabled again from the Cloud console or with `gcloud secrets versions enable N --secret NAME` |
| `gsecret account …` | Local configuration only |

## License

[MIT](LICENSE)
