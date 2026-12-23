# Keyboard shortcuts: which keys are safe

> **Status: built in part.** Shortcuts can be changed in **Settings → Keyboard
> Shortcuts**, with reset, and with warnings for clashes and for keys the system
> keeps. The ideas at the end are not built.

The defaults are in `bothwire-ui/src-tauri/src/settings.rs` and
`bothwire-ui/src/keybindings.ts`, which must agree. This note records why they were
chosen.

## A terminal cannot use most Ctrl keys

Ctrl plus a letter is input for the device or the shell: Ctrl+C interrupts, Ctrl+D
ends input, Ctrl+Z suspends, and shells, vim and tmux use most of the rest. An app
shortcut there would take the key away from the program in the terminal, also over
SSH. On macOS the app therefore uses Cmd, which never reaches the terminal. On Windows
and Linux it needs Ctrl+Shift.

## Keys that macOS keeps

| Keys | Used for |
|---|---|
| Ctrl+arrows, and Ctrl+1 to 9 if turned on | Mission Control and Spaces |
| Cmd+Space, Cmd+Option+Space | Spotlight |
| Cmd+Tab, Cmd+`, Cmd+H, Cmd+M, Cmd+Q | Switching and hiding apps |
| Cmd+Ctrl+Space, Cmd+Ctrl+F | Character viewer, full screen |
| Cmd+Shift+3, 4 and 5 | Screenshots |

## What that leaves

| Keys | How safe |
|---|---|
| Cmd+Shift+letter | Best on macOS |
| Cmd+Option+letter | Good, but types a character on some keyboard layouts |
| Ctrl+Shift+letter | Good on every system |
| Ctrl+digit | Good; clashes with Spaces for people who turned that on |
| F1 to F12 | May need Fn |

## Ideas that are not built

- Export and import of the shortcuts as a file.
- Presets that match TeraTerm or PuTTY.
- Sequences of two keys, which would avoid every clash above.
