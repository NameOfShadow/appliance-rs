Output evidence/appliance-v0.3.0-contrast-raw.mp4
Require appliance
Require bwrap
Require script

Set Shell bash
Set FontSize 22
Set Width 1300
Set Height 650
Set Padding 32
Set Margin 12
Set MarginFill "#121417"
Set BorderRadius 12
Set WindowBar Rings
Set Theme { "name": "Appliance", "black": "#1C1F24", "red": "#FF8B88", "green": "#8DDBA9", "yellow": "#F4CE85", "blue": "#A3C7FC", "magenta": "#D4B8EC", "cyan": "#A2D9DB", "white": "#F5F6F7", "brightBlack": "#A5AFBA", "brightRed": "#FFA4A0", "brightGreen": "#A5E5BC", "brightYellow": "#F9DFA6", "brightBlue": "#BAD7FF", "brightMagenta": "#E5CEF9", "brightCyan": "#BCE7E9", "brightWhite": "#FFFFFF", "background": "#1C1F24", "foreground": "#F5F6F7", "cursor": "#F5F6F7", "selection": "#404B55" }
Set Framerate 20
Set TypingSpeed 45ms

Hide
Type `script -qef --log-out evidence/contrast/terminal.log --log-timing evidence/contrast/terminal.timing -c 'bwrap --bind / / --dev-bind /dev /dev --bind "$PWD" /tmp --chdir /tmp/workbench bash /tmp/demo-shell-contrast.sh'; exit`
Enter
Wait+Line@45s /^[$] *$/
Ctrl+L
Sleep 400ms
Show

Type "appliance --version"
Enter
Sleep 1.2s
Type "appliance new edge"
Enter
Wait+Line@15s /^[$] *$/
Sleep 1.5s
Type "cd edge"
Enter
Type "appliance doctor --format iso --provider qemu"
Enter
Wait+Line@90s /^edge [$] *$/
Sleep 3s
Ctrl+L
Type "appliance build"
Enter
Wait+Line@300s /^edge [$] *$/
Sleep 2.6s
Ctrl+L
Type "appliance run --provider qemu --headless"
Enter
Wait+Line@120s /^edge [$] *$/
Sleep 4s
Hide
Type "exit"
Enter
