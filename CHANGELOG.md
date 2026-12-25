# Changelog

## 0.1.1 - 2026-12-25

New:

- A blind benchmark shows live what each agent renders and does, and its time. The agents are only "Agent 1", "Agent 2":
  which version each one is stays hidden until you have ranked the results. In Runs, a build at work shows the same.
- A benchmark that is not running can be removed from the list, with its results, pictures, ranking, notes, work folders
  and what Claude Code and Codex kept of its sessions. Cases and versions stay. If something still uses one of its
  files, or Windows would not let one be deleted, nothing is removed and the message says what is in the way.
- A new benchmark can give its builds other minutes than the case says; the case keeps its own.
- A version can be removed from the list of a new benchmark. The benchmarks made with it keep their copy.
- Settings has a "Skills repo" folder, which `bbench` uses too, and fills the whole width of the window.

Changed:

- Every build is told how to run Blender: small checks in EEVEE, Cycles and baking on the graphics card. Times of new
  benchmarks do not compare exactly with older ones.
- While you have not ranked a blind benchmark, `bbench wait` only counts its runs by state, and `bbench` says what kind
  of trouble there is instead of the exact reason, as both could tell which agent is which. `bbench show` still gives
  everything.
- In a new version, "Skills" is now called "Skills and agent": the agent prompt was always copied along with the skills.

Fixed:

- A damaged or copied file no longer leads a build to the work of another one. A build whose work is not surely its own
  is lost, its folder stays and is named, and it is paid again only when you ask.
- A Codex build that a power cut stopped early can still go on in its session.
- A benchmark that was stopped after some builds says "Stopped", not "Not started", and counts what is built before the
  pictures are there.
- Claude Code's project folders that a finished build left empty are removed.

Known limits:

- A copy of a benchmark, or one restored from a backup or moved to another drive, cannot go on with builds that were cut
  short. They are paid again only when you ask.
- On a drive such as exFAT, a benchmark cannot be removed in the app: delete its folder by hand.
- Work folders of builds that 0.1.0 left unfinished can stay when a benchmark is removed; the message names them.
- A blind benchmark made by 0.1.0 only counts its builds while it runs, as their order would tell the versions.
- The cost of a stopped Claude build is unknown.
- The programs are not signed, so Windows may warn at the first start.

## 0.1.0 - 2026-12-25

First release.

- Builds the same Blender model from the same prompt and pictures with several versions (a Claude or GPT model, an
  effort, a state of the Blender skills), up to 5 times each, and shows the results side by side from every angle.
- A model of your choice reviews the results blind; the versions are ranked by quality and time.
- You can rank the results yourself, blind or not, and write notes.
- `bbench` does the same for AI agents without a window; several windows and benchmarks work side by side.
- A build that was stopped or cut off goes on in the same session, in the time it had left. When that is not certain,
  it is built again only if you say so.
- Builds of one version share the prompt cache, and a review answer that is paid for is never bought twice.

Known limits:

- Going on with a cut session was tried with stand-ins, not yet with the real Claude Code and Codex.
- The cost of a stopped Claude build is unknown.
- The programs are not signed, so Windows may warn at the first start.
