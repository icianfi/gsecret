# Decisions

Why gsecret has the shape it has. One section per decision, oldest first; each records
what was true when it was made and what it costs.

| | |
|---|---|
| Format | title, status, the constraint, the decision, the cost |
| Status | `Accepted` or `Superseded by N`: nothing is deleted, only superseded |
| Numbering | append only; a number is never reused |

---

## 1. gsecret stores no credentials

**Status:** Accepted, 0.1.0

Reading and publishing secrets takes a Google identity, and a tool that stores one
becomes a target worth stealing.

Every token comes from `gcloud auth print-access-token --configuration <cfg>`
(`src/gcp/gcloud.rs`), lives in memory for as long as the client does and is renewed
once on a 401. gsecret has no refresh tokens, service account keys or passwords, and
writes none to disk. `config.toml` only names the gcloud configuration and the project.

The cost is depending on a working `gcloud` on the `PATH` and one child process per
client. In exchange, a stolen `config.toml` is worth nothing, and access is revoked in
Google, not in gsecret.

## 2. Publishing a version disables the older ones

**Status:** Accepted, 0.1.0

Rotating a secret means the old value stops being valid. If the older versions stay
`ENABLED`, any client pinned to a version number keeps reading the compromised or
expired value, and nobody notices.

`gsecret set` and editing in the TUI call `commands::rotate`: `addVersion`, then
`disable` on every `ENABLED` version other than the new one. A failure to disable one
does not stop the others; the result lists the ones still enabled and the CLI exits
with 1. `--keep-previous` publishes without disabling anything. Versions are disabled,
not destroyed: they can be enabled again from the console or `gcloud`.

The cost is that a consumer pinned to a specific version starts failing as soon as the
secret is rotated. That is the intended behaviour, but it is worth knowing before
rotating in production.

## 3. A `POST` is never retried

**Status:** Accepted, 0.1.0

`addVersion` is not idempotent: if the request arrives and the response is lost,
repeating it creates a second version with the same value, and the rotation would then
disable the first.

Only `GET` requests retry, 3 attempts in all, on 429 and 503, with exponential backoff
(`src/gcp/client.rs`). A `POST` that gets a server or network error reports it as is.
The one exception is a 401, which means the server did nothing: the token is renewed and
the request repeated once.

The cost is that a transient 503 during a rotation means running the command again by
hand. In exchange, gsecret never creates duplicate versions on its own.

## 4. The release binary cannot be pointed elsewhere

**Status:** Accepted, 0.1.0

The tests need to send every request to a mock server, and the simplest way is an
environment variable with the base URL. In a release binary that same variable would
send the account's access token, and every value published, wherever the environment
said.

`GSECRET_SECRETMANAGER_URL` is read only under `debug_assertions`
(`src/gcp/client.rs`), which is what `cargo test` builds. CI builds the release binary
and fails if the variable's name appears in it, and checks that it does appear in the
debug one, so a renamed variable cannot pass for the wrong reason.

The cost is that `cargo test --release` cannot run the integration tests.

## 5. TLS uses aws-lc-rs, for post-quantum key exchange

**Status:** Accepted, 0.1.0

gsecret started with rustls on *ring*, the smaller provider. rustls 0.23.48 deprecated
*ring*'s provider because it has no post-quantum key exchange. For gsecret that matters
more than for most clients: what travels over the connection is the value of secrets,
which often live for years. Traffic recorded today could be decrypted once a large
enough quantum computer exists ("harvest now, decrypt later"); a post-quantum key
exchange closes that door. The access token, by contrast, expires within the hour.

The client installs the `aws-lc-rs` provider (`src/http.rs`), whose key exchange tries
X25519MLKEM768 first, and a test checks that order. `secretmanager.googleapis.com`
negotiates X25519MLKEM768 with TLS 1.3; *ring* is no longer in the dependency tree.

The cost is a bigger binary (about 1.4 MB more), a longer build, and a C library
(aws-lc) compiled for each target, including the static Linux ones.

## 6. The demo is a second store, not a fake server

**Status:** Accepted, 0.2.0

`gsecret demo` needs the real TUI and commands over made-up data. Pointing the client
at a fake Secret Manager inside the binary would need the API URL to be changeable in
release builds, which [decision 4](#4-the-release-binary-cannot-be-pointed-elsewhere)
rules out, and an HTTP server in the binary.

Instead the TUI, the commands and `rotate` talk to a `SecretStore` trait
(`src/store.rs`). `GcpStore` is Secret Manager; `DemoStore` (`src/demo.rs`) is the
made-up project in memory. The demo runs the same rotate, diff and confirm code as a
real account, and its tests cover it without a mock server.

The cost is one more layer between the TUI and the API, and a fixture that has to keep
behaving like Secret Manager (`latest`, disabled and destroyed versions, errors).

## 7. A merge that raises the version publishes it

**Status:** Accepted, 0.2.2

Until 0.2.1 a release was a pull request that set the version by hand in six places,
then a tag pushed by the maintainer. The goal was to publish on merge without storing a
token with write access: every archive is attested by the Release workflow, and a
long-lived secret that can push would be the easiest way around that.

Tools that open the release pull request themselves (release-plz, release-please) need
such a token: what the workflow token creates starts no other workflow, so their pull
request would get no CI and `main` requires it. They also write the CHANGELOG from
commit messages, where gsecret's is written for people.

Instead, `.github/scripts/bump-version.sh` prepares the pull request and, on a push to
`main`, the Release workflow publishes when that commit raised the version in
`Cargo.toml` and the version has no tag; publishing creates the tag with the workflow
token. Each push to `main` runs in a concurrency group of its own, so a later push
cannot drop a pending release, and only the commit that raised the version publishes
it. That needs the tag ruleset to allow
creating `v*` tags: GitHub refuses the GitHub Actions app as a bypass actor on a
repository owned by a user ("must be part of the ruleset source or owner
organization"), so the ruleset keeps only its update and deletion rules. Checked on a
throwaway repository: the workflow token could create the tag but neither move nor
delete it, and the tag it created started no `push: tags` workflow, so a release is
never published twice.

The cost is that anyone with write access can create a `v*` tag; today that is the
maintainer alone. The Release workflow still refuses a tag that does not match
`Cargo.toml` or is not on `main`.

## 8. gsecret checks for new releases, and can update itself

**Status:** Accepted, 0.3.0

People installed with a script and then never heard of a fix again. A notice needs to
know the latest release, which means a call to GitHub, the first connection gsecret
makes to anything but Google.

The check runs in the background and only ever feeds a cache (`update-check.json`):
the TUI and the commands read the file, so nothing waits on the network. It runs at
most once a day, because releases are rare and a secrets tool should call out as little
as it can, and a failure counts as a check so an offline laptop does not retry on every
start. Commands start it, and print the notice, only when stderr is a terminal, so
captured output stays clean and a CI job without a terminal never calls GitHub. A check
is recorded before it starts, and one whose answer cannot be recorded never starts. The request carries no
token, account or secret name, and `GSECRET_NO_UPDATE_CHECK` turns it off.

`gsecret update` checks a release exactly as `install.sh` does: the `.sha256` always,
the build attestation through `gh` when it is logged in. Requiring the attestation
would lock out everyone without `gh`; verifying Sigstore inside gsecret would add a
large cryptographic dependency. Every check runs before a single rename in the
binary's own directory, so a failure leaves the installed file as it was. A `cargo
install` copy is left to cargo.

As with [decision 4](#4-the-release-binary-cannot-be-pointed-elsewhere), the URLs are
fixed in the release binary; the variables that point them at a test server exist in
debug builds only, and a debug build without them never calls GitHub.

The cost is a call to GitHub a day from every interactive user who leaves it on, and
an `update` whose guarantee without `gh` is integrity, not provenance.
