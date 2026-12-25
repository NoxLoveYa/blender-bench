# Changelog

## Unreleased

- You rank results by giving each one a grade from 1 to 10, one large model after the other, instead of sorting them in
  a dock. Side by side compares two, Overview shows all. The order and the ranking of the versions follow from the
  grades, and `bbench notes` shows them. Rankings made before stay as they are.
- There every result is a live 3D model: drag to turn, drag with the right button to move, wheel to zoom, and all
  models turn together. Where 3D does not work, the pictures show as before.
- Compare shows the results as live 3D models too, as many as you choose, with the reference beside them. The buttons
  for the angles show the pictures a reviewer sees.
- While a blind benchmark runs, every build has its place on the page from the start. Its model stands there in 3D as
  soon as it has written one, marked "So far", and each newer one takes its place. When the build is finished its final
  model stands there, and a click opens it large.
- A model with a texture that cannot be used now shows without that texture instead of not at all.
- In narrow windows the angles of a model are in one menu, so that they no longer cover it.

## 0.1.1 - 2026-12-25

- A benchmark that is not running can be removed from the list: its results, pictures, ranking and notes, its work
  folders and what Claude Code and Codex kept of its sessions. Cases and versions stay. It is refused, with nothing
  removed, while something uses the benchmark or one of these files, or a program runs from one of its folders. The
  work folders of builds that 0.1.0 left unfinished stay, and the message names them. A copy of a benchmark, or one
  restored from a backup or moved to another drive, takes over no work folder or session of the original: its builds
  that were cut short are lost, and are paid again only when you ask.
- A benchmark that was stopped after some builds says "Stopped", not "Not started", and counts what is built before
  the pictures are there.
- Claude Code's project folders that a finished build left empty are removed.
- A new benchmark can give its builds other minutes than the case says; the case keeps its own.
- A version can be removed from the list of a new benchmark. The benchmarks made with it keep their copy.
- Settings fill the whole width of the window.
- Every build is told how to run Blender: small checks in EEVEE, Cycles and baking on the graphics card. Times of new
  benchmarks do not compare exactly with older ones.
- Settings has a "Skills repo" folder; `bbench` uses the same one.
- A blind benchmark shows live the latest render of each agent at work, what the agent does now and its time. The agents
  are only "Agent 1", "Agent 2": which version each one is stays hidden until you have ranked the results. In Runs, a
  build at work says what it does now and shows its latest render.
- While you have not ranked a blind benchmark, `bbench wait` gives how many of its runs are in each state, and no
  longer each run with its time: that would tell which agent is which. For the same reason `bbench` then says what
  kind of trouble there is and what to do, in place of the engine's reason or error, and lists no version ids.
  `bbench show` still gives everything.
- In a new version, "Skills" is now called "Skills and agent": the agent prompt was always copied along with the skills.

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
