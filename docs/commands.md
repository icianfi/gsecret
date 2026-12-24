# Commands

`gsecret` with no subcommand opens the [TUI](usage.md#the-tui). Every command takes
`--account <name>`; without it the default account is used ([Accounts](usage.md#accounts)).

| Command | Does |
|---|---|
| [`gsecret account add`](#gsecret-account) | Saves an account; the first one becomes the default |
| [`gsecret account list`](#gsecret-account) | Lists the accounts, `*` marking the default |
| [`gsecret account default`](#gsecret-account) | Changes the default account |
| [`gsecret account remove`](#gsecret-account) | Deletes an account |
| [`gsecret list`](#gsecret-list) | The ids of the project's secrets |
| [`gsecret versions`](#gsecret-versions) | The versions of a secret, newest first |
| [`gsecret get`](#gsecret-get) | A value, byte for byte, on stdout |
| [`gsecret set`](#gsecret-set) | Publishes a new version and disables the others |
| [`gsecret demo`](#gsecret-demo) | The TUI, or any of the four above, on made-up secrets |
| [`gsecret update`](#gsecret-update) | Installs the latest release, or reports it with `--check` |

## gsecret account

```sh
gsecret account add <name> --configuration <cfg> --project <project>
gsecret account list
gsecret account default <name>
gsecret account remove <name>
```

| Flag | Meaning |
|---|---|
| `--configuration` | The gcloud configuration whose credentials are used (`gcloud config configurations list`) |
| `--project` | The GCP project id |

These commands touch only the local `config.toml`, never GCP. `add` refuses a name that
already exists and empty values.

```
$ gsecret account list
  NAME  CONFIGURATION  PROJECT
* dev   dev            my-project-dev
  prod  prod           my-project-prod
```

## gsecret list

```sh
gsecret list [--json]
```

One secret id per line. With `--json`, an array:

```json
[
  {
    "id": "db-pass",
    "create_time": "2026-11-17T10:00:00.000000Z",
    "labels": { "team": "core" }
  }
]
```

## gsecret versions

```sh
gsecret versions <secret> [--json]
```

```
$ gsecret versions db-pass
VERSION  STATE      CREATED
      3  ENABLED    2026-11-17T10:00:00.000000Z
      2  DISABLED   2026-11-10T09:12:00.000000Z
      1  DESTROYED  2026-10-02T16:40:00.000000Z
```

`STATE` is `ENABLED`, `DISABLED`, `DESTROYED` or, for a state gsecret does not know,
`UNKNOWN`. With `--json`, an array of `{"number", "state", "create_time"}`.

## gsecret get

```sh
gsecret get <secret> [--version <N|latest>]
```

Writes the value to stdout exactly as stored, with no newline added, so it can be
redirected or captured as is. `--version` takes a version number or `latest`, Secret
Manager's alias for the newest version, which is the default.

```sh
DB_PASS=$(gsecret get db-pass)
gsecret get tls-key --version 4 > key.pem
```

## gsecret set

```sh
gsecret set <secret> [--from-file <path>] [--keep-previous] [--allow-empty] [--json]
```

Reads the new value from stdin, or from `--from-file`, byte for byte. Publishes it as a
new version and then disables every other `ENABLED` version of the secret.

| Flag | Does |
|---|---|
| `--from-file <path>` | Reads the value from that file instead of stdin |
| `--keep-previous` | Publishes and leaves the older versions enabled |
| `--allow-empty` | Allows an empty value, which is otherwise refused |
| `--json` | Prints the outcome as JSON |

The value is never an argument: `gsecret set NAME value` is refused, and so is a `set`
whose stdin is a terminal with no `--from-file`.

```sh
printf '%s' 's3cr3t' | gsecret set db-pass       # printf, so no trailing newline
gsecret set tls-key --from-file ./key.pem
gsecret get db-pass | gsecret set db-pass-copy --keep-previous
```

The secret must exist already; gsecret publishes versions, it does not create secrets
(`gcloud secrets create`).

```
$ printf '%s' 's3cr3t' | gsecret set db-pass
published db-pass version 4
disabled: 3, 2
```

With `--json`:

```json
{"disabled":[3,2],"failed":[],"list_error":null,"new_version":4}
```

The version is published first. If an older version then cannot be disabled, gsecret
still tries the others, and the output names the ones that are still enabled
(`still enabled: 2 (disable failed: …)`, or `failed` in JSON) with exit code 1. If the
versions cannot even be listed, nothing is disabled and `list_error` says why. Either
way, the new version exists: run `gsecret versions` to see the state and disable the
rest from the TUI.

## gsecret demo

```sh
gsecret demo                  # the TUI
gsecret demo list [--json]
gsecret demo versions <secret> [--json]
gsecret demo get <secret> [--version <n|latest>]
gsecret demo set <secret> [--from-file <path>] [--keep-previous] [--allow-empty] [--json]
```

The TUI and the four secret commands, with the same flags, output and exit codes, on
`acme-demo`: seven made-up secrets held in memory. It reads no config file, runs no
gcloud and opens no connection, and `--account` is ignored. Writes change only the
in-memory copy, and each run starts from the same data, so a `set` does not show up in
the next `versions`:

```console
$ gsecret demo versions api-key
VERSION  STATE      CREATED
      3  ENABLED    2026-11-04T08:41:27Z
      2  DISABLED   2026-06-15T14:03:10Z
      1  DESTROYED  2026-03-02T09:12:44Z
$ printf 'x\n' | gsecret demo set app-env
published app-env version 3
disabled: 2
```

![The gsecret commands run on the demo project](demo-cli.gif)

## gsecret update

```sh
gsecret update            # install the latest release over this binary
gsecret update --check    # only report
```

Asks GitHub for the latest release. If it is not newer, prints
`gsecret vX is already the latest version.` and exits 0. Otherwise `--check` prints
`Update available: vX -> vY` and the command that installs it; without `--check` the
release is downloaded, checked against its `.sha256` and, when `gh` is logged in, its
build attestation, and put in place of the running binary:

```console
$ gsecret update
Update available: v0.2.1 -> v0.3.0
Build attestation verified
Updated gsecret v0.2.1 -> v0.3.0.
```

Exit code 1 when GitHub cannot be reached, a check fails (nothing is replaced), the
copy was installed by `cargo` or the directory is not writable. Details and the
background notice: [Updating](usage.md#updating).

## Scripting

### Exit codes

| Code | Means |
|---|---|
| `0` | Success |
| `1` | An error, or a `set` that published but left some older version enabled |
| `2` | A usage error: a bad flag, an unknown account, an invalid id, a missing value |

### Errors

Without `--json`, an error is one line on stderr: `error: <message>`. With `--json`, it
goes to stdout as:

```json
{"error":{"kind":"not_found","message":"Secret Manager returned HTTP 404"}}
```

`kind` is stable and is one of:

| Kind | When |
|---|---|
| `usage` | The command line or the account is wrong (exit code 2) |
| `auth` | gcloud could not issue a token, or Secret Manager answered 401 or 403 |
| `not_found` | Secret Manager answered 404: no such secret, version or project |
| `gcp` | Any other answer from Secret Manager, or one gsecret could not read |
| `io` | A local problem: `gcloud` missing, a file that cannot be read, stdout closed |

The messages are for people and may change; [docs/troubleshooting.md](troubleshooting.md)
explains the common ones. No error message ever includes a secret's value.

### Retries

A read (`GET`) is retried on 429 and 503, three attempts in all. A write (`POST`) is never
retried, so a slow answer cannot turn into two versions. Either kind is retried once
after a 401, with a fresh token: a 401 means the server did nothing.
