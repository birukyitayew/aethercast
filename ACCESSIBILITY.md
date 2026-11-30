# Accessibility

AetherCast aims to be usable by everyone who wants to cast their Linux
screen to a TV — including people who navigate by keyboard, use a screen
reader, or rely on their desktop's contrast, text-size, and colour settings.

This file states that commitment honestly. AetherCast is pre-1.0 and has
had no accessibility audit yet, so nothing here is a conformance claim.
Where something is inherited from GTK, or planned but not yet done, it
says so. See [Known limitations](#known-limitations) for what is still
missing.

## Our commitment

- Accessibility barriers are treated as **bugs**, not feature requests.
- The graphical client should be fully usable without a mouse.
- Every control should have a visible, understandable label.
- Status and errors should be explained in plain text, not shown only
  as colour, an icon, or a silent empty list.
- The command-line daemon (`aethercastd`) should remain usable in a
  terminal, so people who prefer text, scripts, or a terminal screen
  reader are not locked out of the core functions.
- We will not ship a release that knowingly regresses keyboard or
  screen-reader access that used to work.

## What exists today

### The graphical client

The client (`aethercast`) is a GTK4 and libadwaita application built
from standard widgets: an `AdwApplicationWindow` with a header bar, a
`PreferencesPage` with grouped rows, a device list, a session list,
and a diagnostics group.

- **Controls are real buttons with text labels** — Cast, Stop, and the
  refresh button — not icon-only controls. The refresh and Cast buttons
  also carry tooltip text explaining what they do.
- **State is text, not colour alone.** The empty state explains *why*
  no sink was found (for example, that the adapter is 2.4 GHz-only, or
  that the radio is not answering), and the diagnostics group shows the
  adapter, radio, station, and WFD element as labelled rows with text
  subtitles.
- **Keyboard navigation is the standard GTK kind:** Tab / Shift-Tab to
  move focus, arrow keys in lists, Enter or Space to activate the
  focused control. There are no custom keyboard shortcuts yet, and no
  action in the client requires a mouse gesture.
- **Screen-reader support is inherited from GTK4** through AT-SPI, so a
  screen reader such as Orca should be able to read the window's labels,
  buttons, and rows. That has **not been tested in this project yet**
  (see below).

### The command-line daemon

`aethercastd` is a text interface: `doctor`, `arm`, `recover`,
`discover`, `cast`, and the other commands print plain text, and
`--json` produces machine-readable output where it is supported.
That makes the daemon usable from a terminal and scriptable, and it
works without a display or a sound card.

## Supported environments

- **Operating system:** Linux.
- **Sessions:** X11 and Wayland — these are the v1 scope in the
  [README](README.md).
- **Desktops:** any desktop that runs GTK4 and libadwaita applications.
  GNOME is the primary target; cross-desktop use (for example KDE or
  XFCE) is an aim of the project, not something that has been tested
  for accessibility here.
- **System settings:** the client follows the desktop's GTK theme and
  font scaling through GTK4/libadwaita. Dark style, large text, and
  high-contrast settings are applied by the desktop, not by AetherCast
  itself, and have **not been verified in this project**.
- **Language:** English only for now. There is no translation or
  localisation infrastructure in the client yet, so the interface,
  diagnostics, and documentation are all in English.

## Known limitations

Status as of 2026-11-30 (`main` @ `5e6a734`). These are the gaps we
know about; reporting a new one is welcome (see below).

1. **No accessibility audit has been done.** The accessibility smoke
   test — keyboard-only navigation and screen-reader labels — is a
   Phase 2 exit gate in
   [`docs/research/05-product-architecture.md`](docs/research/05-product-architecture.md),
   and accessibility and translations are listed as still to do in
   [`docs/roadmap.md`](docs/roadmap.md). Until that work lands, treat
   the claims in this file as intentions, not verified results.
2. **No screen-reader testing is recorded.** Orca or any other screen
   reader has not been run against the client in this project, so
   reading order, announcements of state changes (for example when a
   sink appears or a session fails), and the usefulness of the labels
   are all unverified.
3. **No explicit accessibility labelling beyond the widget labels.**
   The code sets no explicit accessible names, descriptions, or roles
   beyond what the standard GTK widgets provide, and there are no
   mnemonics or keyboard shortcuts.
4. **High contrast, reduced motion, and large text are unverified.**
   The client does not set its own colours, so it should follow the
   desktop theme, but nobody has checked it against a high-contrast
   theme or at large text sizes in this project.
5. **Diagnostics are text-heavy.** There are no audio cues or
   alternative formats for status, and long diagnostic text is not
   summarised.
6. **Casting itself is visual.** A cast shows the screen on the TV;
   AetherCast does not describe the on-screen content, and audio is a
   separate stream. Someone who cannot see the TV cannot verify from
   the client alone what the TV is showing.
7. **No accessibility settings in the app.** There is no in-app
   setting for text size, contrast, or reduced motion; those come from
   the desktop.

## How to report a barrier

If you hit a barrier using AetherCast — or contributing to it — please
tell us. A report does not need to be a full bug report to be useful;
what you could not do, and what you were using, is enough.

1. Open an issue at
   <https://github.com/birukyitayew/aethercast/issues/new?template=bug_report.yml>
   and choose the bug-report template.
2. Say what you were trying to do, what happened instead, and what you
   expected.
3. Include, if you can:
   - the assistive technology and version (for example Orca 48, or a
     terminal screen reader), and how it was configured;
   - the desktop and session type (for example GNOME / Wayland);
   - the distribution and version;
   - whether you were using the graphical client or `aethercastd`;
   - the steps to reproduce, and the exact text of any message shown.
4. Do **not** include Wi-Fi passwords, tokens, or private screen
   content. Sanitise logs and screenshots before attaching them, as
   the bug-report template asks.

We treat accessibility reports as bugs, and we will triage them as
such. If a barrier turns out to be in GTK, libadwaita, or another
upstream component rather than in AetherCast, we will say so and
forward it upstream where we can.

Questions and design discussion about accessibility can also go to
[Discussions](https://github.com/birukyitayew/aethercast/discussions).

## What happens next

The planned accessibility work, in [`docs/roadmap.md`](docs/roadmap.md)
Phase 2, is:

- an accessibility audit of the client;
- a keyboard-only smoke test;
- a screen-reader label check;
- translations, so the interface is not English-only.

When that work lands, this file will be updated with what was tested,
on which desktop and assistive technology, and what the results were.
Until then, the most useful contribution is a report of a real barrier
on real hardware — including "this did not work" — with the environment
details above.
