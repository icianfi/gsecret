# Troubleshooting

Each entry starts with the message gsecret prints. In the TUI the same message appears in
a notice as `✗ <kind>: <message>`; with `--json` it is the `message` of the error object
([Errors](commands.md#errors)).

## gcloud and credentials

### `gcloud was not found on PATH; install the Google Cloud SDK`

gsecret runs `gcloud` to get each token. Install the
[Google Cloud SDK](https://cloud.google.com/sdk/docs/install) and check that
`command -v gcloud` finds it in the same shell.

### `gcloud could not issue a token for configuration `dev` (…); run `gcloud auth login --configuration dev``

The configuration is not logged in, its login expired, or it does not exist. The text in
brackets is what gcloud said. Run the command at the end of the message, then try again.
`gcloud config configurations list` lists the configurations that exist.

If the account points at the wrong configuration, remove it and add it again:
`gsecret account remove dev && gsecret account add dev --configuration … --project …`.

### `gcloud auth print-access-token timed out; run …`

gcloud took more than 60 seconds. It usually means it is waiting for something it
cannot ask for here, such as a reauthentication. Run
`gcloud auth print-access-token --configuration <cfg>` by hand to see what it wants.

## Secret Manager answers

### `… (HTTP 403); run `gcloud auth login --configuration …``

The identity has a token but not the permission. The part before `(HTTP 403)` is
Google's own explanation and usually names the permission that is missing. Grant the
role from [docs/gcp.md](gcp.md), or check that the account uses the configuration and
project you meant: `gsecret account list`.

A 403 that mentions the API being disabled means the project does not have
`secretmanager.googleapis.com` enabled ([docs/gcp.md](gcp.md#2-the-secret-manager-api-enabled-on-the-project)).

### `… (HTTP 401)`

gsecret already renewed the token once and Secret Manager refused the new one as well.
Log in again with the command in the message.

### `Secret Manager returned HTTP 404`, `… (HTTP 404)`

The secret, the version or the project does not exist as written. Check the project in
`gsecret account list` and the secret in `gsecret list`. `gsecret set` cannot create a
secret: create it first with `gcloud secrets create <name> --project <project>`.

Reading the value of a disabled or destroyed version also fails; Secret Manager decides
the status code. `gsecret versions <secret>` shows each version's state.

### `Secret Manager returned HTTP 429` or `HTTP 503`

Secret Manager is throttling or unavailable. Reads have already been retried three
times by then; wait and try again. A write is never retried, so check with
`gsecret versions <secret>` whether the version was published before trying again.

Errors from a call that reads a value never include Google's response, because that
response could carry the value; those say only `Secret Manager returned HTTP <code>`.

## The command line

### `no account selected; pass --account (…)`, `unknown account `x` (…)`

There are several accounts and no default, or the name is wrong. The message lists the
known accounts. `gsecret account default <name>` sets the default.

### `no accounts configured; run `gsecret account add``

Add one: [Getting set up](usage.md#getting-set-up).

### `no value: pipe it on stdin (`... | gsecret set NAME`) or pass --from-file`

`gsecret set` never takes the value as an argument, and refuses to read it from a
terminal: pipe it in or point at a file ([gsecret set](commands.md#gsecret-set)).

### `the value is empty; pass --allow-empty to publish it anyway`

An empty value is usually a mistake, such as a variable that was not set. Pass
`--allow-empty` if you meant it.

### `invalid secret id `…``, `invalid version `…`: use a number or `latest``

Secret ids may contain letters, digits, `-` and `_`, up to 255 characters. Versions are
numbers or `latest`.

## `gsecret set` left versions enabled

```
published db-pass version 4
disabled: 3
still enabled: 2 (disable failed: …)
```

The new version exists and the exit code is 1. The reason after `disable failed:` is
usually a missing `secretmanager.versions.disable` permission. Disable the rest with `x`
in the TUI or with `gcloud secrets versions disable 2 --secret db-pass`.

`could not list versions, so none were disabled; …` means the same, for every older
version: the new one was published and the previous ones may all still be enabled.

## The TUI

### `no clipboard tool found (tried …)`

`y` needs `pbcopy` on macOS, or `wl-copy`, `xclip` or `xsel` on Linux. Install one and
try again.

### `<binary, N bytes>: binary values …`

The value is not UTF-8 text, so the TUI neither shows nor edits it. Use
`gsecret get <secret> > file` and `gsecret set <secret> --from-file file`.

### The confirmation dialog says `… more lines (enlarge the terminal to see them)`

The changes do not fit in the terminal. Make it taller, or cancel and look at the value
with `v` first.

### `gsecret` prints the help instead of opening the TUI

The TUI needs a terminal on both stdin and stdout. Inside a pipe, or with output
redirected, gsecret prints the help instead.
