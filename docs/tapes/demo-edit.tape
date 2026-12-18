# The edit-and-publish loop, on the synthetic data `gsecret demo` provides.
# It touches no GCP project, runs no gcloud and reads no configuration file.
# `target/release` goes first on PATH, so the recording shows the binary this
# checkout builds, never an older installed one. Run from the repository root:
#
#   cargo build --release && vhs docs/tapes/demo-edit.tape
#
Output docs/demo-edit.gif

Require vim

Set FontSize 16
Set Width 1400
Set Height 800
Set Padding 24
Set TypingSpeed 70ms

Hide
# An empty config directory, and vim without any user configuration that does
# not print the temporary file's path when it opens it
Type `export PATH="$PWD/target/release:$PATH" GSECRET_CONFIG_DIR="$(mktemp -d)" EDITOR="vim -Nu NONE --cmd 'set shortmess+=F'"`
Enter
Type "clear"
Enter
Show

Sleep 500ms
Type "gsecret demo"
Sleep 600ms
Enter
Sleep 2s

# app-env is a ~30-line .env; Enter loads its versions
Down
Sleep 700ms
Enter
Sleep 1500ms

# r reveals the newest enabled version, Esc hides it again
Type "r"
Sleep 3s
Escape
Sleep 600ms

# e opens it in $EDITOR: change one line deep in the file
Type "e"
Sleep 1500ms
Type "/LOG_LEVEL"
Enter
Sleep 600ms
Type "$"
Type "ciw"
Sleep 300ms
Type "warn"
Escape
Sleep 1200ms
Type ":wq"
Sleep 400ms
Enter

# The diff shows only the changed line and its context, then asks
Sleep 4500ms
Type "y"

# Published as version 3; version 2 is disabled, so one stays live
Sleep 3500ms
Type " "
Sleep 1200ms

# r now reveals version 3, with the new line
Type "r"
Sleep 3500ms

Type "q"
Sleep 1s
