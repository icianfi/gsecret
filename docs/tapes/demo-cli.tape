# The commands, on the synthetic data `gsecret demo` provides.
# It touches no GCP project, runs no gcloud and reads no configuration file.
# Each command starts again from the same data, so the `set` at the end does
# not change what the commands before it show.
# `target/release` goes first on PATH, so the recording shows the binary this
# checkout builds, never an older installed one. Run from the repository root:
#
#   cargo build --release && vhs docs/tapes/demo-cli.tape
#
Output docs/demo-cli.gif

Require gsecret
Require jq

Set FontSize 16
Set Width 1400
Set Height 800
Set Padding 24
Set TypingSpeed 50ms

Hide
Type `export PATH="$PWD/target/release:$PATH" GSECRET_CONFIG_DIR="$(mktemp -d)"`
Enter
Type "clear"
Enter
Show

Sleep 500ms
Type "gsecret demo list"
Sleep 500ms
Enter
Sleep 2s

Type "gsecret demo list --json | jq -c '.[] | {id, labels}'"
Sleep 500ms
Enter
Sleep 3s

Type "gsecret demo versions api-key"
Sleep 500ms
Enter
Sleep 2500ms

Type "gsecret demo get db-password"
Sleep 500ms
Enter
Sleep 2500ms

Type "printf 'NEW_EXAMPLE=1\n' | gsecret demo set app-env --json"
Sleep 500ms
Enter
Sleep 3500ms
