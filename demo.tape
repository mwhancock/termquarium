# Output file (supports .gif, .mp4, .webm)
Output assets/demo.gif

# Terminal window & typography
Set Shell "bash"
Set FontFamily "JetBrains Mono"
Set FontSize 12
Set Width 1600
Set Height 1200
Set Padding 12
Set Framerate 15
Set LoopOffset 100%

# Gruvbox Dark palette to match your TUI
Set Theme {
  "name": "GruvboxDark",
  "black": "#282828",
  "red": "#cc241d",
  "green": "#98971a",
  "yellow": "#d79921",
  "blue": "#458588",
  "purple": "#b16286",
  "cyan": "#689d6a",
  "white": "#a89984",
  "brightBlack": "#928374",
  "brightRed": "#fb4934",
  "brightGreen": "#b8bb26",
  "brightYellow": "#fabd2f",
  "brightBlue": "#83a598",
  "brightPurple": "#d3869b",
  "brightCyan": "#8ec07c",
  "brightWhite": "#ebdbb2",
  "background": "#282828",
  "foreground": "#ebdbb2",
  "cursor": "#ebdbb2"
}

# Launch quietly without recording the shell command
Hide
Type "./target/release/termquarium --no-audio"
Enter
Sleep 2s
type " "
sleep 1s
Show

# Let the tank run and show swimming, plants, and bubbles
Sleep 4s

# Feed the fish
Type "f"
Sleep 3s

# Toggle inspector or open/close a quick overlay
Tab
Sleep 2.5s
Tab
Sleep 2s

# Clean exit before ending recording
Hide
Type "q"
Sleep 500ms
