# Name-clearance sweep — 2026-11-30 (Issue #7)

**Scope.** Second sweep for the `AetherCast` name, for the pre-release
clearance gate in [ADR-0004](adr/0004-name-aethercast.md) and
[Issue #7](https://github.com/birukyitayew/aethercast/issues/7).
First sweep: 2026-10-20 (GitHub, npm, PyPI only). This sweep, 2026-11-30:
GitHub, GitLab, npm, PyPI, crates.io, Flathub, Docker Hub; domain and
handle availability; app-store search; public web search for registered
trademarks (USPTO, EUIPO, UK IPO). No Rust code changed.

> **This is NOT a full legal trademark clearance.** It is a
> registry-and-web sweep by a non-lawyer, done without signing in to any
> register and without paying for a search. It does not clear the name
> legally, and it must not be cited as doing so. What a lawyer / full
> search would still need to check is listed at the end of this note.

## Verdict

**No live trademark in the casting/display category was found, and no
rename trigger in ADR-0004 fires. The name stays `AetherCast`.**

Two findings are new since 2026-10-20 and are recorded here rather than
hidden, because both are live uses of the same name:

1. **A live commercial product called `aetherCAST` sells podcast
   publishing** at <https://aethercast.studio/> — "Stitch, Transcribe,
   and Publish Your Podcast in One Click", early access / launching
   soon, paid plans $29/mo and $99/mo (page fetched 2026-11-30).
   Different category from display casting (podcast/audio publishing,
   not screen mirroring), so it does not meet the ADR-0004 rename
   trigger ("a live trademark in the casting/display category"), and no
   registered trademark for it surfaced. But it is a live commercial
   use of the identical name in an adjacent streaming/publishing
   category, and a lawyer should assess likelihood of confusion before
   any commercial use of our name.
2. **A small public repo uses `aethercast` as the package name of an
   "Offline Screen Mirroring Application"**:
   [`wencilyngarnica/mirror-screen`](https://github.com/wencilyngarnica/mirror-screen)
   (`package.json`: `"name": "aethercast"`, `"private": true`,
   created and last updated 2026-06-10, 0 stars, 0 forks). Same
   category as ours, but a one-day-old stub, unpublished (`private:
   true`, and no `aethercast` package appears on npm), with no
   trademark. It is common-law use to note, not a live trademark, so
   it does not fire the rename trigger either — but it is the closest
   same-category live use after the dormant ubports project, and it
   should be part of the lawyer's common-law check.

## What was checked, 2026-11-30

### GitHub — GitHub code search, `search_repositories` for `aethercast`

44 repositories match. Classification (all 44 reviewed by name,
description, language, stars, dates; READMEs/package files read where
the category was ambiguous):

| Bucket | Count | Notes |
| --- | --- | --- |
| Ours | 1 | `birukyitayew/aethercast` (Rust, created 2026-10-20) |
| Dormant prior art, same category | 2 | `ubports/aethercast` (archived 2022-11-24; mirror updated 2025-12-26; description says migrated to `gitlab.com/ubports/development/core/aethercast`); `fredldotme/aethercast` (C++, created 2022-05-25, no activity since; README is the same ubports "remote display management service" text — a stale copy/fork-era snapshot, not a live product) |
| Same-category live use (tiny, unpublished) | 1 | `wencilyngarnica/mirror-screen` — see §Verdict, item 2 |
| Weather apps ("aether" + "forecast") | ~15 | e.g. `dickyzibran/AetherCast` (React weather dashboard, README read), `munadirkhan/AetherCast` (OpenWeather), `boras-pl/AetherCast` (Rust/Slint weather app), `briannoel-tech/aethercast-weatherapp`, `Rajivjha003/aethercast-weather`, `T-Santhoshini2007-TECH/AetherCast_weather_forecasting`, `praveenraja143/weather-dashboard` ("AetherCast" weather dashboard). Different category; the name is a weather pun, not a casting product. |
| Podcast / audio streaming | 3 | `bharathreddy55/AetherCast-MERN` ("AetherCast — A production-ready podcast streaming platform", 1 star); `neha654/Podcast-Stream-Service` ("AetherCast — A full-stack MERN Podcast Streaming Platform"); `rameyjm7/aether-cast` ("AetherCast turns local broadcast FM from an SDR into a browser-playable radio stream"). Adjacent category, same name family; see the `aethercast.studio` finding above. |
| Time-series forecasting | 2 | `Purvaxx/aethercast` (README read: "Universal Time-Series Forecasting Platform", Python); `C-RAGHUL/aethercast-nowcast`. Different category. |
| Gesture / hand-tracking sandboxes | 3 | `UnnamedPeople-Chin/AetherCast` ("144 FPS browser and Electron hand-tracking particle physics sandbox", updated 2026-11-28); `Ashdas1411/AetherCast` ("Gesture-controlled RPG", MediaPipe); `Ashdas1411/AetherCast-EnemyAI-RL`. Different category; listed on VibeCruiser as "AetherCast Real-Time Hand-Tracking Sandbox". |
| Other / indeterminate | ~17 | Small stubs, student projects and empty repos with no README or no description (e.g. `TheApexCode/aethercast` — `package.json` is a generic `react-example`, `private: true`, no casting content; `vinceslade-dev/Aethercast` "Dev for new app"; `Misha-Chan/aethercast`; `shanmithat/AetherCast`; `SadisticPsycho/AetherCast`; `Raghul159/AetherCast`; `aethercastle/aethercastle.github.io`; `zainwalletcard-dotcom/-aethercast-p2p`; `franklinilomah5-sketch/skytelligence-ClimeWise-and-AetherCast.`; `Devanshukhandvi2006/expense-tracker-dashboard`; `inschiesqvared/YouTubeApiProject` ("AetherCast is a web app where users can search and watch for YouTube videos"); `AarontheGalaxy/AetherCast`; `Adham-Kishawi/AetherCast`; `Anaghbrati/AetherCast`; `bokkisamjoshi-debug/AetherCastPro`). None is a casting/display product, a package, or a registered mark. |

No GitHub user is named exactly `aethercast` (`search_users` returns
only `aethercastle` and `aethercastlive-art`).

### GitLab

`ubports/aethercast` on GitHub states it migrated to
`gitlab.com/ubports/development/core/aethercast`. The GitLab page
itself could **not** be fetched from this machine (gitlab.com is
blocked by the fetch policy), so the migrated project's current
activity was **not** directly verified. The GitHub mirror was last
updated 2025-12-26 and remains archived; nothing in the public record
suggests the migrated project is an active, released product. Re-check
the GitLab project before the first release.

### Package registries

| Registry | Result, 2026-11-30 |
| --- | --- |
| npm | No `aethercast` package: `site:npmjs.com aethercast` returns no results. The two repos that use the string as a package name are both `private: true` (`wencilyngarnica/mirror-screen`, `TheApexCode/aethercast` is a generic `react-example`). |
| PyPI | No `aethercast` package: `site:pypi.org aethercast` returns only `aether-*` neighbours (`aether-observability`, `aethermesh`, …). No exact-name project. |
| crates.io | No `aethercast` crate: `site:crates.io aethercast` returns no results. Our crates (`aethercast-api`, `aethercastd`, `aethercast-client`) are not published. |
| Flathub | No `aethercast` app: `flathub.org aethercast` web search returns no Flathub listing. Our Flathub ID (`io.github.birukyitayew.aethercast`) is still provisional and unsubmitted. |
| Docker Hub | No `aethercast` image: `hub.docker.com aethercast` web search returns no matching image (nearest hits are unrelated `aether*` / `*cast*` images). |

Caveat: registry "no results" rests on the search index, not on a
signed-in query of each registry's own search API. Re-verify on each
registry's own search page at packaging time.

### Domains, handles, app stores

- **Domains.** `aethercast.com` appeared on a 1 December 2022 .COM
  drop list (JustDropped), i.e. it expired and dropped then. Its
  **current** status was not verified from a registrar in this sweep —
  it may since have been re-registered, parked, or be available. Check
  `aethercast.com` / `.org` / `.io` / `.app` with a registrar before
  the first release; ADR-0004 still lists the domain as pending.
  `aethercast.studio` is taken and live (the podcast product above).
- **Handles.** No exact `aethercast` GitHub user exists (see above).
  Other social handles were not checked account-by-account; check
  them when the project sets up social accounts.
- **App stores.** Web search for `"AetherCast"` with Google Play /
  App Store returns no app of that name — the casting results are
  `AirCast` / `AirDroid Cast` and similar, and the `Aether*` results
  are unrelated (`Aether Player`, a Plex/Jellyfin client). No
  `AetherCast` app was found on either store. The stores' own search
  was not run (no signed-in access); re-check at release time.

### Trademarks — public web search only

No registered trademark for `AETHERCAST` / `Aethercast` surfaced in
public web search for the US, EU, or UK. Specifically: an exact-name
web search returned no USPTO, EUIPO, or UK IPO record and no Justia
record for the mark — only generic how-to-search guidance and
unrelated register entries (e.g. IP Australia results for other
marks). The official registers themselves (USPTO Trademark Search,
EUIPO eSearch plus, UK IPO search) are interactive applications that
were **not** queried directly in this sweep — no sign-in, no paid
search, and no live-browser session were available. A "no record found
by web search" is **not** the same as "no mark exists on the
register". The full register search is on the lawyer's list below.

Related licensed marks, unchanged from ADR-0004: "Miracast" and
"Wi-Fi CERTIFIED" are licensed marks with usage rules — do not use
them in marketing. Nothing in this sweep changes that.

### Adjacent categories

Broadcast / streaming / presentation software was screened as part of
the GitHub and web searches. The nearest hits are the podcast/audio
uses above (`aethercast.studio`, the two MERN podcast platforms, the
FM-radio SDR streamer) and the gesture sandboxes. None is a display
casting product. No live display-casting competitor under this name
was found beyond the dormant ubports project.

## What this sweep does NOT do (what remains for a lawyer / full search)

1. **Direct register searches** — exact-name and fuzzy/phonetic
   searches of USPTO Trademark Search (incl. pending and abandoned),
   EUIPO eSearch plus and TMview, UK IPO, WIPO Global Brand Database
   and Madrid Monitor, across the relevant Nice classes (notably
   Class 9 — software; Class 42 — software services), with a written
   opinion on likelihood of confusion.
2. **Common-law use** — unregistered commercial use of the name in
   the US/EU/UK, including the two live uses found here
   (`aethercast.studio` podcast publishing; `wencilyngarnica`'s
   screen-mirroring repo) and any use that does not appear in a web
   index.
3. **Close variants** — phonetic and spelling neighbours
   (`Athercast`, `Ethercast`, `Aether Cast`, `aether-cast`,
   `AETHERCAST` stylisations) in the same classes; the web sweep
   covered the exact string and the hyphenated `aether-cast` hit only.
4. **Domain disputes and current domain status** — registrar check
   for `aethercast.com` / `.org` / `.io` / `.app`, and UDRP /
   cybersquatting risk for the chosen domain.
5. **Flathub ID / D-Bus name conflicts at submission time** — re-check
   `io.github.birukyitayew.aethercast` when the Flatpak is actually
   submitted, and re-run the GitLab check (blocked in this sweep).
6. **Opposition / watch** — set up a watch for new filings of the
   mark before and after the first release; re-run this sweep if the
   project is commercialised, which is itself an ADR-0004 rename
   trigger.

## Rename triggers — unchanged

None of the ADR-0004 triggers fires on this sweep: no live trademark
in the casting/display category, no user confusion reported, the
domain question is still open (not "cannot be registered cleanly" —
it is unverified), and the project is not commercialised. If any
trigger fires later, all identifiers change together (repository,
D-Bus namespace, Flathub ID, binary names, package names, config
directory), per ADR-0004.

## Method and limits, stated plainly

- Date: 2026-11-30. Sources: GitHub code search via the GitHub API
  (44 repos, all reviewed); public web search; one page fetch
  (`aethercast.studio`, 2026-11-30); registry checks via web search
  index, not signed-in registry queries.
- Not done: live-browser register queries, paid searches, registrar
  WHOIS, social-handle checks, legal advice. This machine has no
  Wi-Fi adapter and no physical Miracast sink; irrelevant to this
  issue, and no hardware claim is made.
- Next re-run: before the first Flathub submission, domain
  registration, or public announcement — or sooner if the project is
  commercialised.
