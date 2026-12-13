# Security

## Where a secret's value can appear

Only in three places:

- **The stdout of `gsecret get`**, byte for byte.
- **The TUI's value panel**, after pressing `r`, and the full-screen view (`v`). It is
  hidden with `r`, with `Esc`, when the selection changes and, in any case, after 30
  seconds. In the full view every key press restarts those 30 seconds, so a long value
  can be read; if nothing is pressed, it hides all the same.
- **The confirmation dialog after an edit** (`e` in the TUI), which shows the changed
  lines of the old and new value, with two unchanged lines around each change; the rest
  of the value is not shown. It goes away when you confirm or cancel; it does not hide
  itself.

And, transiently:

- **The clipboard**, if you press `y` in the TUI. gsecret does not clear it afterwards.
- **The editor's temporary file** (`e` in the TUI): mode `0600` inside a private `0700`
  directory under the system temporary directory. While the editor is open gsecret
  ignores Ctrl-C, SIGHUP and SIGTERM, so it cannot die without cleaning up. When the
  editor returns, even if it failed, everything in that directory is overwritten with
  zeros and deleted. Copies your editor keeps outside that directory (vim undo or swap
  files in `~/.vim`, VS Code backups) are beyond gsecret's control.

## Where it never appears

- **Command-line arguments.** `gsecret set NAME value` does not exist: the value comes
  in through stdin, `--from-file` or the editor. The clipboard is fed through stdin too.
- **Logs, error messages and panic messages.** Errors from an `:access` call do not
  include the response body.
- **`Debug`.** `SecretValue` prints `SecretValue(<redacted, N bytes>)`; it implements
  neither `Display`, `Serialize` nor `Clone`, and zeroes its memory when dropped.
- **`--json` output.** No command's `--json` output includes values.
- **Disk**, except for the editor's temporary file described above.

## Credentials

gsecret stores no tokens. Each client asks
`gcloud auth print-access-token --configuration <cfg>` for one, keeps it in memory and
renews it once on a 401. `config.toml` only holds account, gcloud configuration and
project names, and is written with mode `0600`.

The connection uses TLS through rustls with the aws-lc-rs provider, whose key exchange
is post-quantum (X25519MLKEM768), so traffic recorded today stays protected even
against a future quantum computer ([decision 5](docs/decisions.md)).

The release binary always talks to `https://secretmanager.googleapis.com`. The variable
the tests use to point it at a mock server is compiled into debug builds only, and CI
checks that the release binary does not contain it.

## Writes

- Publishing a version disables every other `ENABLED` version unless `--keep-previous`
  is given. If one cannot be disabled, the others are still tried, the ones that remain
  enabled are reported and the CLI exits with 1.
- A `POST` is never retried on a server error: a repeated `addVersion` would create
  duplicate versions. Only `GET` requests retry (3 attempts on 429/503).

## Reporting a vulnerability

Please report it privately through
[GitHub's private vulnerability reporting](https://github.com/icianfi/gsecret/security/advisories/new)
rather than in a public issue.
