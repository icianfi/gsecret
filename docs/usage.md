# Using gsecret

- [Install](#install)
- [Getting set up](#getting-set-up)
- [Accounts](#accounts)
- [The TUI](#the-tui)
- [Editing and publishing](#editing-and-publishing)
- [Environment](#environment)

## Install

Prebuilt binaries for macOS (Apple silicon and Intel) and Linux (x86_64 and arm64,
static) are attached to every [release](https://github.com/icianfi/gsecret/releases).

### With the install script

```sh
curl -fsSL https://raw.githubusercontent.com/icianfi/gsecret/main/install.sh | sh
```

| Flag | Default | Does |
|---|---|---|
| `--version vX.Y.Z` | the latest release | Installs that release |
| `--dir <path>` | `~/.local/bin` | Installs there; the directory is created if missing |

The script downloads the archive for your machine and its `.sha256`, checks one against
the other and, if `gh` is installed and logged in, runs `gh attestation verify` on the
archive. The checksum proves the download is intact; the attestation proves this
repository's release workflow built it. On any mismatch it stops before installing.
If the directory is not on your `PATH` it says so and prints the line to add.

Running it again upgrades gsecret: the new binary replaces the old one in a single
rename, so a running gsecret is never left with half a file.

### By hand

Pick the archive for your machine: `macos-arm64`, `macos-intel`, `linux-amd64` or
`linux-arm64`.

```sh
VERSION=v0.3.0
F="gsecret-macos-arm64-${VERSION}.tar.gz"
curl -fsSLO "https://github.com/icianfi/gsecret/releases/download/${VERSION}/$F"
curl -fsSLO "https://github.com/icianfi/gsecret/releases/download/${VERSION}/$F.sha256"
shasum -a 256 -c "$F.sha256"                          # Linux: sha256sum -c
gh attestation verify "$F" --repo icianfi/gsecret     # optional, needs gh
tar -xzf "$F" && mv gsecret ~/.local/bin/
```

The macOS binaries are not signed by Apple. Downloaded with `curl` they run as they are;
a file downloaded with a browser is quarantined by Gatekeeper, and
`xattr -d com.apple.quarantine gsecret` releases it.

### From source

With Rust 1.89 or newer:

```sh
cargo install --git https://github.com/icianfi/gsecret gsecret
```

### Updating

gsecret asks GitHub for the latest release at most once a day, in the background, and
keeps the answer in `update-check.json` beside `config.toml`; nothing waits for it.
When a newer release exists:

- the TUI shows `↑ vX.Y.Z · gsecret update` at the right of its header, the version in
  yellow; it re-reads the answer once a minute, so a check that finishes while it is
  open shows up;
- a command that succeeds prints `gsecret vX.Y.Z is available (current vA.B.C). Run
  'gsecret update'.` on stderr after its output, only when stderr is a terminal.
  Redirected or captured stderr (`2>/dev/null`, cron, most CI) sees nothing and starts
  no check; a script run from a terminal inherits it, so set
  `GSECRET_NO_UPDATE_CHECK=1` there to keep it quiet. If the configuration directory
  cannot be written, no check runs at all.

`gsecret update` downloads the release for your machine and checks it like the install
script: its `.sha256` always, and its build attestation when `gh` is installed and
logged in (otherwise it says it skipped it and how to run it). It then runs the new
binary's `--version` and replaces the installed file in one rename. Any failure leaves
the installed binary as it was. `gsecret update --check` only reports.

A copy installed with `cargo install` is never replaced; `update` prints the `cargo
install` command instead. If the binary's directory is not writable, reinstall with
`install.sh --dir` somewhere you own, or run `update` with sudo.

`GSECRET_NO_UPDATE_CHECK=1` turns the background check and the notice off;
`gsecret update` still works when run by hand. `gsecret demo` never checks.

### Uninstall

Delete the binary (`~/.local/bin/gsecret`, or `~/.cargo/bin/gsecret` after
`cargo install`) and, if you want, the configuration directory listed under
[Environment](#environment). gsecret leaves nothing else behind.

## Getting set up

1. **Install the [Google Cloud SDK](https://cloud.google.com/sdk/docs/install)** so that
   `gcloud` is on your `PATH`.
2. **Have a gcloud configuration that is logged in.** gsecret uses named configurations,
   so each account can use a different Google identity:

   ```sh
   gcloud config configurations create dev
   gcloud auth login --configuration dev
   ```

   An existing configuration works as is; `gcloud config configurations list` shows them.
3. **Check the permissions** on the project: [docs/gcp.md](gcp.md).
4. **Add an account** and open the TUI:

   ```sh
   gsecret account add dev --configuration dev --project my-project-dev
   gsecret
   ```

5. **To copy values**, gsecret needs a clipboard tool: `pbcopy` on macOS (always there),
   and `wl-copy`, `xclip` or `xsel` on Linux.

## Accounts

An account is a name for a pair: the gcloud configuration whose credentials are used, and
the project whose secrets are listed.

```sh
gsecret account add dev  --configuration dev  --project my-project-dev
gsecret account add prod --configuration prod --project my-project-prod
gsecret account list            # * marks the default
gsecret account default prod
gsecret account remove dev
```

Every command takes `--account <name>`. Without it gsecret uses the default account (the
first one added, or the one set with `account default`), or the only account if there
is just one. Removing the default account leaves no default.

## The TUI

`gsecret` with no subcommand opens the TUI on the default account; `gsecret --account
prod` opens it on another. When stdin or stdout is not a terminal it prints the help
instead.

![A tour of the gsecret TUI on the demo project](demo-tui.gif)

The header names the account and the project. Below it, the secrets on the left, the
versions of the selected secret on the right, and the value underneath, masked as
`••••••••` until you reveal it. Each version shows its state with a symbol: `●` enabled,
`○` disabled, `✗` destroyed.

The footer lists only the keys that do something right now. `r`, `v` and `y` appear once
the secret's versions are loaded, and `x` only on an `ENABLED` version in the versions
pane.

| Key | Action |
|---|---|
| `j` / `k`, `↓` / `↑` | Move |
| `Tab`, `h` / `l` | Switch pane |
| `/` | Filter secrets (substring, case-insensitive); `Enter` applies, `Esc` clears |
| `Enter` | Load the versions of the selected secret |
| `r` | Reveal or hide the value of the selected version (or of the newest `ENABLED` one) |
| `v` | Show the value full screen, with scrolling and search (reveals it if needed) |
| `y` | Copy the value to the clipboard |
| `e` | Edit the value of the newest `ENABLED` version and publish it |
| `x` | In the versions pane, disable the selected version |
| `R` | Reload the list of secrets |
| `Esc` | Hide the value |
| `q`, `Ctrl-C` | Quit |

A revealed value hides itself after 30 seconds, and also with `r`, with `Esc` and when
the selection changes. The clipboard is not cleared afterwards; the message after `y`
says so.

### The demo

`gsecret demo` opens the same TUI on `acme-demo`, a made-up project with seven secrets
that live in memory: no GCP, no gcloud, no config file, no network. Everything works,
including editing, publishing and disabling, but only on that in-memory copy, and each
run starts again from the same data. Every value says `EXAMPLE` or `demo`. The commands
work the same way: `gsecret demo list`, `gsecret demo get db-password`, and so on
([gsecret demo](commands.md#gsecret-demo)).

### The full view

`v` shows the value on the whole screen. Long lines wrap.

| Key | Action |
|---|---|
| `j` / `k`, `↓` / `↑` | One row |
| `Space` / `b`, `PgDn` / `PgUp`, `Ctrl-d` / `Ctrl-u` | One page |
| `g` / `G`, `Home` / `End` | Top / bottom |
| `/` | Search the value (substring, case-insensitive). Highlights every match and jumps to the first as you type; `Enter` keeps the search, `Esc` cancels it |
| `n` / `N` | Next / previous match; the footer shows `match 2/5` |
| `y` | Copy the value |
| `r` | Hide the value and close the view |
| `Esc`, `q`, `v` | Close the view (`Esc` clears the search first, if there is one) |

In the full view every key press restarts the 30 seconds, so a long value can be read;
with no key pressed it hides all the same.

### Binary values

A value that is not UTF-8 text is shown as `<binary, N bytes>`. The TUI neither shows
nor edits it: use `gsecret get` and `gsecret set --from-file`.

## Editing and publishing

`e` opens the value of the newest `ENABLED` version in `$VISUAL`, else `$EDITOR`, else
`vi`. Save and quit to go on; leave the value as it was to cancel. If the editor adds a
trailing newline the original value did not have, gsecret removes it.

Before anything is written, a dialog shows:

- the secret, the project and how many older versions will be disabled;
- a summary, such as `Changes: +1 −1 lines`;
- the changed lines, removed in red with `-` and added in green with `+`, each with two
  unchanged lines around it in grey. The rest of the value stays off the screen and is
  counted as `⋯ 148 unchanged lines`.

`y` publishes; any other key cancels. If the changes do not fit, the dialog says how many
lines it left out; a taller terminal shows them.

`x` disables a single version, with the same kind of confirmation.

The value is in a file only while the editor is open: mode `0600`, in a private `0700`
directory under the system temporary directory, overwritten with zeros and deleted as
soon as the editor returns. [SECURITY.md](../SECURITY.md) has the details, including the
copies some editors keep elsewhere.

## Environment

| Variable | Used for |
|---|---|
| `GSECRET_CONFIG_DIR` | The directory of `config.toml`. Default: `~/Library/Application Support/gsecret` on macOS, `~/.config/gsecret` on Linux (`$XDG_CONFIG_HOME/gsecret` if set) |
| `VISUAL`, `EDITOR` | The editor for `e`, in that order; `vi` if neither is set |
| `PATH` | Where `gcloud`, the clipboard tool, `tar` and (optionally) `gh` are found |
| `GSECRET_NO_UPDATE_CHECK` | Anything but empty or `0` turns off the new-version check and notice ([Updating](#updating)) |

`config.toml` holds account, configuration and project names only, never a token or a
value, and is written with mode `0600`. `update-check.json`, beside it, holds the
latest release's version and when it was checked.
