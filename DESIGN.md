# Casylum design

Casylum's interface is a work tool. People spend long stretches in it reading what the agent did and deciding what to allow, so it favours calm and clear over expressive. The brand shows in a few small details, not in decoration.

## Layout

Three flat columns, separated by 1px lines, with no floating cards:

- **Sidebar** (260px, a shade darker than the chat): the hexagon mark, wordmark and LarpAI Labs credit, folder switcher, New chat, Commands, Projects (each folds open to its chats), the other chats, and Settings and the light/dark switch at the bottom. Skills and MCP servers live in Settings.
- **Chat**: a 52px header (project / chat title, token usage, panel toggle) above one centred column, at most 768px wide.
  - Your messages sit right-aligned in a tinted bubble. The agent's replies are plain text with no bubble.
  - Tool steps are a flat list of rows: icon, verb, target, then status. When a step expands, a short rounded elbow drops from its icon into the output, tinted by the step's status.
  - When a reply hits the model's output limit and goes on by itself, a thin accent line labelled "auto continue" separates the two parts. The hidden message that asks the model to continue is never shown.
  - While a run is going, the last line says "Working for 12s", or "Waiting for your approval".
  - The composer is a rounded box: permission mode on the left, model and send on the right.
- **Side panel** (resizable, 440px by default): Plan, Changes, Files and Terminal tabs.

When the chat column is narrower than 600px, token usage hides and the composer controls wrap.

## Colour

Soft graphite neutrals with a faint violet cast and one periwinkle accent. Neither variant uses pure black or pure white: the dark background is lifted and its text slightly softened, and the light background is off-white, to keep glare down in long sessions. Tokens are defined on `[data-theme]` in `src/styles.css`, and every component reads them.

This is the default **Casylum** theme. Twelve more themes (Claude, Claude Blue, Catppuccin, Gruvbox, Nord, Solarized, Tokyo Night, Rosé Pine, One, GitHub, Everforest, Dracula) live in `src/lib/themes.ts`, each with a dark and a light variant (Claude uses colourless greys with terracotta only as an accent, blue links and grey hover tints; Claude Blue swaps the terracotta for the Casylum periwinkle. A theme may also set `--link`, `--bubble`, `--bubble-ink`, `--accent-soft` and `--accent-soft-strong` through its `extra` field); they override the same tokens inline on `<html>`. The appearance setting (Dark, Light or Match system) and the sidebar's sun/moon button pick the variant of whichever theme is selected. New themes must keep `--muted` at 4.5:1 on `--bg` and `--canvas`.

| Token | Dark | Light | Use |
| --- | --- | --- | --- |
| `--canvas` | `#17181d` | `#e9eaef` | Sidebar, app background |
| `--bg` | `#1c1d23` | `#f4f4f7` | Chat and side panel |
| `--surface` | `#23242b` | `#fbfbfc` | Composer, menus, modals |
| `--text` | `#dcdee6` | `#25272f` | Body text |
| `--muted` | `#9a9dab` | `#5c5f6c` | Secondary labels (4.5:1 or better on `--bg` and `--canvas`) |
| `--accent` | `#a7acf2` | `#5257c0` | Primary actions, focus, the current item |
| `--accent-2` | `#8fd3dc` | `#2a8f9c` | Only in the logo hexagon and the working sweep |

Status colours keep fixed meanings: `--mint` for done and added lines, `--rose` for errors and removed lines, `--amber` for caution (Auto-edit mode, modified files). Use the accent for state: what is selected, current or waiting on you. Never use it as decoration.

## Type

- **Instrument Sans** (variable, weights 400 to 700, widths 75% to 100%) for UI text: chrome is 13 to 14px.
- **Inter** for reading: messages, the composer and the thought process. Chat text is 14px with 1.68 line height by default; Settings > Appearance offers Small (13px), Large (15.5px) and Larger (17px) through `--chat-size`. The wordmark and headings use a condensed width (80 to 90%) to give them a voice without needing a second family.
- **Geist Mono** for code, paths, diffs, key caps and the terminal.
- Section labels are in sentence case. Don't use tracked all-caps labels.

## Motion

- One signature moment: while the agent works, a band of light travels the composer's edge (`--sweep`).
- Other motion only answers what you do: menus rise, chevrons rotate, rows highlight on hover.
- `prefers-reduced-motion` turns the sweep into a static accent border and cuts other animation short.

## Floor

- Every interactive element shows a visible focus ring (`:focus-visible`, the accent at 70%).
- Text contrast is AA in both themes.
- Status never relies on colour alone: each step also shows a check, spinner, cross or shield icon.
