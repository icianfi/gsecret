# A tour of the TUI, on the synthetic data `gsecret demo` provides.
# It touches no GCP project, runs no gcloud and reads no configuration file.
# `y` copies a made-up value to the clipboard of the machine that records.
# `target/release` goes first on PATH, so the recording shows the binary this
# checkout builds, never an older installed one. Run from the repository root:
#
#   cargo build --release && vhs docs/tapes/demo-tui.tape
#
Output docs/demo-tui.gif

Require gsecret

Set FontSize 16
Set Width 1400
Set Height 800
Set Padding 24
Set TypingSpeed 80ms

Hide
Type `export PATH="$PWD/target/release:$PATH" GSECRET_CONFIG_DIR="$(mktemp -d)"`
Enter
Type "clear"
Enter
Show

Sleep 500ms
Type "gsecret demo"
Sleep 600ms
Enter
Sleep 2s

# / filters the secrets as you type; Enter keeps the filter
Type "/"
Sleep 400ms
Type "stripe"
Sleep 800ms
Enter
Sleep 800ms

# Enter loads the versions: ● enabled, ○ disabled
Enter
Sleep 1500ms

# r reveals the value, y copies it
Type "r"
Sleep 2500ms
Type "y"
Sleep 2500ms

# Both versions are live mid-rotation: hide the value, select version 1,
# and x disables it, after asking
Escape
Sleep 500ms
Down
Sleep 700ms
Type "x"
Sleep 2500ms
Type "y"
Sleep 2500ms
Type " "
Sleep 1s

# Back to the secrets, and clear the filter
Tab
Sleep 500ms
Type "/"
Sleep 400ms
Escape
Sleep 1s

# service-account-json in the full view, with search
Up 6
Down 3
Sleep 800ms
Enter
Sleep 1200ms
Type "v"
Sleep 2s
Type "/"
Sleep 400ms
Type "client"
Sleep 1s
Enter
Sleep 1s
Type "n"
Sleep 2s
Type "q"
Sleep 1s

# A binary value is never printed, only its size
Tab
Sleep 400ms
Down 3
Sleep 600ms
Enter
Sleep 1200ms
Type "r"
Sleep 2500ms

Type "q"
Sleep 1s
