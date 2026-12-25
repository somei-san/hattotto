<div align="center">
  <img src="assets/app-icon.png" alt="Hattotto" width="128" />
  <h1>🐻 Hattotto (貼っとっと)</h1>
  <p>Sticky notes you slap onto the desktop, with a bear paw on top<br>Lightweight, native, and it feels like macOS Stickies</p>
</div>

<p align="center">
  <a href="README.ja.md">日本語</a>
</p>

<p align="center">
  <img src="assets/hero.svg" alt="Hattotto screenshot" width="600" />
</p>

## Highlights

The main differences from macOS Stickies

- You can write Markdown
- Clicking one note brings every note to the front
  - Handy when you open it from a launcher (Alfred and friends) or Mission Control!
- Deleted notes can be restored from the trash
- The buttons you reach for can be shown right on the note

## Features

- 📋 Markdown support
  - 👀 Markdown syntax shows only for the bold text or link under the cursor — everything else stays rendered
  - ✏️ Input help, such as continuing a list on Enter
  - 🔗 Pasted rich text becomes Markdown
- 🪟 Clicking one note brings every note to the front
- 🎨 Six color themes
- 🗑️ Trash that keeps up to 200 deleted notes for restoring
- 🔍 Per-note zoom (⌘+ / ⌘- / ⌘0)
- 🧲 Gather scattered notes around the focused one without overlapping (View menu / menu bar / right-click)
- 📌 The menu bar icon offers a new note, bringing all notes to the front, arranging, the trash, settings and help
- 🌐 Japanese and English UI, following the OS locale or pinned in settings
- ⚙️ Settings for the default color, opacity, zoom for new notes, which buttons to show, delete confirmation, menu bar icon visibility and start at login

## Install

### Homebrew (recommended)

```bash
brew trust somei-san/tap
brew install --cask somei-san/tap/hattotto
```

`brew trust` is needed once. Since Homebrew 6, casks from an untrusted tap are not loaded, and skipping this makes `brew upgrade` pass over hattotto without an error — you would not notice it stopped updating.

> **Note:** The app is not code-signed, so the quarantine attribute is removed for you at install time.

## Command Line

Read, add, edit and delete notes from a terminal or an AI agent. Installing with Homebrew gives you the `hattotto` command.

```bash
hattotto list                         # List notes (id, color, first line)
hattotto list --json                  # JSON including the full text
hattotto show 64d2b347                # Print one note (a unique prefix of the id is enough)
hattotto add "Buy milk"               # Add a note and print its id
hattotto add --color blue - < memo.md # Add a note from stdin
hattotto check 64d2b347 milk          # Tick the checkbox that mentions "milk"
hattotto uncheck 64d2b347 --line 3    # Untick the checkbox on line 3
hattotto edit 64d2b347 "New text"     # Replace the whole text (- reads stdin)
hattotto delete 64d2b347              # Move a note to the trash
```

Commands that change notes start the app if it isn't running. If you are typing in the note, what you type on other lines is kept. You can undo `edit` and `check` with ⌘Z in that note. `delete` moves the note to the trash without asking, so restore it from there if you made a mistake (empty notes are not kept in the trash).

### Let AI agents use it

Having the command installed is not enough for an agent to know about `hattotto`. Install the skill (instructions written for agents) and you can just say "put that on a sticky note". It works with Claude Code, Codex and others, and needs Node.js.

```bash
npx skills add somei-san/hattotto --skill hattotto-sticky-notes -g
```

If you don't use skills, add this line to `~/.claude/CLAUDE.md` or `~/.codex/AGENTS.md` instead.

```markdown
Use the `hattotto` command to read and edit the sticky notes on my desktop. Run `hattotto --help` for usage.
```

## Where data is stored

```
~/Library/Application Support/com.hattotto.app/
├── notes.json      # notes
├── settings.json   # settings
└── trash.json      # trash (up to 200 notes)
```

## Links

- [Development guide](DEVELOPMENT.md) (Japanese only)
- [Homebrew tap repository](https://github.com/somei-san/homebrew-tap)

## Support

[![Buy Me a Coffee](https://img.shields.io/badge/Buy%20Me%20a%20Coffee-support-FFDD00?logo=buymeacoffee&logoColor=black)](https://buymeacoffee.com/somei)

## About the name

“貼っとっと” is Kumamoto dialect for “it’s stuck up there”.
