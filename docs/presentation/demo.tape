# Records the live demo as a video:  vhs docs/presentation/demo.tape   (needs HARNESS_API_KEY in the shell)
Output harness-demo.mp4
Set Shell zsh
Set FontSize 24
Set Width 1600
Set Height 900
Set Padding 30
Set Theme "Catppuccin Mocha"
Set PlaybackSpeed 1.6
Hide
Type "source ~/.zshrc 2>/dev/null; clear" Enter
Sleep 2s
Show
Type "DEMO_AUTO=1 bash ~/Downloads/harness-demo.sh" Sleep 1s Enter
Sleep 85s
