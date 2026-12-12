---
name: try-window
description: Runs this app on a hidden display with made-up chats, an own keyring and no network, then takes screenshots, sends keys and clicks, and measures start time, CPU and memory. Use to see a UI change, reproduce a visual or keyboard bug, compare two builds, back up a speed claim, or check that the app still starts, whenever running the real app would show a window on the owner's screen or touch their account.
---

# Try the window

Never start the app directly. That opens a window on the owner's screen, with their messages and their account. The script below runs it in isolation: a hidden display, a temporary home folder, a separate keyring and no network.

## Get a binary

Use `target/release/<app>` when it is newer than your change. Otherwise build once, within the rules in `CLAUDE.md`. A worktree has no build cache, so build in the main checkout if it is free.

## Run it

Write the steps as a shell file. `shot <name>` saves a screenshot, and `xdotool` sends input. `$APP_PID` is the running app and `$OUT` the output folder.

```bash
cat > "$SCRATCH/steps.sh" <<'STEPS'
shot start
xdotool mousemove 150 420 click 1; sleep .5
xdotool type --delay 30 "hello :smi"; sleep .5
shot emoji-names
xdotool key Escape
xdotool key ctrl+k; sleep .3
shot search
STEPS

.claude/skills/try-window/scripts/try-window.sh target/release/<app> "$SCRATCH/steps.sh" "$SCRATCH/out"
```

Look at the PNG files with the image reader before you say that something works. `app.log` in the same folder has the output of the app.

The window is 1280 by 800 in the middle of a 1440 by 900 screen. It starts with 60 chats, three of them pinned and long, with photos, groups and unread chats. "Connecting…" is expected, because there is no network. So is the message that there is no tray.

Set `THEME=sand` or `THEME=midnight` for the theme. Set `SETTINGS` to a JSON object for other settings, such as `SETTINGS='{"zoom":200,"large_text":true}'`.

## Measure

`measure <label> <count> <command>` runs a command and writes the CPU time of the window thread per repetition to `measure.txt`:

```bash
measure typing 33 xdotool type --delay 40 "the quick brown fox jumps over it"
measure idle 1 sleep 3
memory after-typing
```

- Compare two builds in the same session and run each at least three times. Other agents use this computer, so a single number means little.
- The hidden display draws in software. Use the numbers to compare builds, not as real frame times.
- `start.txt` has the time until the window exists. The first frame comes later. Every run starts without caches, so the real app starts faster.

## What it cannot check

Sending and receiving, calls, the tray, notifications, Wayland focus and the graphics driver. Say so in the pull request instead of implying that they were tested.
