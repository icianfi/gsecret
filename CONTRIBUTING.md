# Contributing

Thanks for helping. Bugs and ideas go in an
[issue](https://github.com/icianfi/gsecret/issues); a vulnerability goes through
[private reporting](SECURITY.md#reporting-a-vulnerability), never a public issue.

## Building

Rust 1.89 or newer, on macOS or Linux.

```sh
cargo build
cargo run -- --help
cargo run                     # the TUI, on your default account
```

## Before a pull request

CI runs the same checks; running them first saves a round trip.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
cargo deny --locked check     # cargo install cargo-deny
shellcheck install.sh .github/scripts/*.sh
```

CI also builds with the minimum supported Rust (`cargo +1.89.0 check --locked
--all-targets`), audits the workflows with
[zizmor](https://github.com/zizmorcore/zizmor) (`zizmor --offline .github/workflows`),
and checks that the release binary does not contain the test-only endpoint variable.

## Tests

The tests never touch the network or a real project. The Secret Manager API is mocked
with [wiremock](https://crates.io/crates/wiremock), and a debug build reads
`GSECRET_SECRETMANAGER_URL` to point the client at the mock. That variable is compiled
into debug builds only: the release binary always talks to
`secretmanager.googleapis.com` ([decision 4](docs/decisions.md)).

The TUI is drawn into ratatui's `TestBackend`, so a test can read the screen as text and
check what is visible, such as a key in the footer or a line of the diff.

A change in behaviour comes with a test that failed before it.

## Demo GIFs

The GIFs in the README and the docs are recorded with [VHS](https://github.com/charmbracelet/vhs)
from the tapes in `docs/tapes/`, on `gsecret demo`, so they show no real project. Each
tape puts `target/release` first on `PATH`, so it records the binary this checkout builds:

```sh
cargo build --release
vhs docs/tapes/demo-edit.tape     # docs/demo-edit.gif, the one at the top of the README
vhs docs/tapes/demo-tui.tape      # docs/demo-tui.gif
vhs docs/tapes/demo-cli.tape      # docs/demo-cli.gif
```

Re-record the ones a change to the TUI or the output makes stale, in the same pull request.
The landing page, `site/index.html`, uses the same three GIFs; merging a new one redeploys it.
Its link preview, `site/og.png`, is the confirm dialog from `demo-edit.gif` (at 18 s) at
1200×630; regenerate it when that GIF changes:

```sh
ffmpeg -ss 18 -i docs/demo-edit.gif -frames:v 1 \
  -vf "scale=1102:630:flags=lanczos,pad=1200:630:49:0:color=0x171717" -y site/og.png
```

## Rules that are not negotiable

These are what gsecret promises in [SECURITY.md](SECURITY.md); a change that breaks one
will not be merged.

- A secret's value never reaches an argument, a log, a `Debug` or `Display` output, an
  error, a panic message or `--json`. It lives in `SecretValue`, which redacts itself and
  zeroes its memory.
- Nothing is written to disk except the editor's temporary file.
- A `POST` is never retried, except once after a 401.
- No credential is stored.

## Pull requests

`main` only changes through pull requests, and CI must pass. Commit messages and pull
request titles follow [Conventional Commits](https://www.conventionalcommits.org):
`feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `ci:`, `chore:`. A user-visible change
adds a line under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md).

## Releasing

For maintainers.

1. Move the `## [Unreleased]` entries under a new `## [X.Y.Z] - YYYY-MM-DD` heading and
   set `version = "X.Y.Z"` in `Cargo.toml` and in `site/index.html` (CI checks that they
   match). Merge that through a pull request.
2. Optionally, run the Release workflow by hand (`workflow_dispatch`): it builds the four
   archives as a dry run and publishes nothing.
3. Tag the merged commit on `main` and push the tag:

   ```sh
   git tag vX.Y.Z && git push origin vX.Y.Z
   ```

The Release workflow checks that the tag matches `Cargo.toml`, that the commit is on
`main` and that `CHANGELOG.md` has the version's section. It then runs CI, builds and
attests the macOS and Linux archives, and publishes the GitHub release with that
CHANGELOG section as its notes.
