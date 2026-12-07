Output screenshots/victory-linux-suite-tui.gif
Set Shell "bash"
Set FontSize 14
Set Width 1280
Set Height 800
Set Padding 12
Set Theme "TokyoNight"

# Record from apps/victory-linux-suite after `cargo build --release --locked`.
# Requires vhs (https://github.com/charmbracelet/vhs) with ttyd + ffmpeg.
#   vhs victory-linux-suite.tape

Type "./target/release/victory-linux-suite"
Enter
Sleep 4s

Type "1"
Sleep 3.5s

Type "2"
Sleep 4s

Type "3"
Sleep 4s

Type "f"
Sleep 3.5s
Escape
Sleep 1s

Type "g"
Sleep 3.5s
Escape
Sleep 1s

Type "1"
Sleep 1s
Type "s"
Sleep 5s
Type "s"
Sleep 2s

Type "q"
Sleep 500ms
