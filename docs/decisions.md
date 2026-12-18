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

gsecret started with rustls on *ring*, the smaller provider (gtunnel made the same
choice). rustls 0.23.48 deprecated *ring*'s provider because it has no post-quantum key
exchange. For gsecret that matters more than for most clients: what travels over the
connection is the value of secrets, which often live for years. Traffic recorded today
could be decrypted once a large enough quantum computer exists ("harvest now, decrypt
later"); a post-quantum key exchange closes that door. The access token, by contrast,
expires within the hour.

The client installs the `aws-lc-rs` provider (`src/http.rs`), whose key exchange tries
X25519MLKEM768 first, and a test checks that order. `secretmanager.googleapis.com`
negotiates X25519MLKEM768 with TLS 1.3; *ring* is no longer in the dependency tree.

The cost is a bigger binary (about 1.4 MB more), a longer build, and a C library
(aws-lc) compiled for each target, including the static Linux ones.

## 6. The demo is a second store, not a fake server

**Status:** Accepted, unreleased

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
