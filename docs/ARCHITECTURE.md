# How blender-bench works

It gives the same Blender case to several versions (a model, an effort and a commit of the skills), up to five
times each, then renders every result with the same cameras. A model can then score the results without knowing
who made them, and the owner can rank them blind and write notes. `crates/bench` does the work and knows no UI. `app` is the
window (native-ui-kit), `crates/cli` is `bbench`, the same for agents (`docs/AGENT-GUIDE.md`). Both share the types in
`crates/bench/src/model.rs` and the calls in `lib.rs`.

## Files

```
cases/<id>/case.json, prompt.md, refs/     tracked
versions/<id>.json                         tracked
blender/photograph.py                      checks and renders one result
blender/convert.py                         makes a `.glb` of the `.blend` of a build at work; built into the app
experiments/.holds/<id>.hold               against a removal: see "Removing a benchmark"
experiments/<id>/                          not tracked
  experiment.json                          title, created, parallel, order of the runs; written last
  lock                                     held by the runner at work, so there is only one; made with the experiment
  alive, starting, stop, stop.lock, stopped-at, worker.log      the background process: see below
  case/                                    frozen copy of the case; its `minutes` may be the owner's for this benchmark
  running-blender.md                       frozen copy of the text that tells every build how to run Blender
  versions/<id>/version.json, skills/, agent.md     frozen; no skills or agent.md for `none`
  runs/<version>-<n>/outcome.json, prompt.md, log.jsonl, stderr.log, photograph.log, work.txt,
                     session.txt, resume.md, log.<n>.jsonl and stderr.<n>.log (earlier parts of a resumed build),
                     out/, work/ (what else the build left), shots/<view>.png, shots/turn/00.png to 35.png
  judgement.json         the owner's ranking and notes; judgement.lock: one write at a time
  reviews/review-<n>/review.json, work.txt, pass-<p>.json (run, letter, marks, note),
                     pass-<p>.prompt.md, .letters.json, .log.jsonl, .stderr.log (pass-<p>-2.*, -3.* and on: its
                     later sessions),
                     pass-<p>.damaged-<n>.json (a marks file that could not be used, kept)
```

In the state folder (`%LOCALAPPDATA%\blender-bench`), besides `work/`: `owners/<a>-<b>.json`, whose the work folder
`work\<a>\<b>` is, and `removals/<id>-<time>.json`, what a removal has still to do.

A folder is listed once it has `experiment.json` or `lock`: one that lost the first is listed as damaged and `stop`
works on it, one that was never made to the end is not listed.

JSON files are written to a temporary name, then renamed, so that a reader never sees half a file. Ids (folder and file
names) are letters, digits, `-`, `_` and `.`.

A video in `refs/` (mp4, webm, mov) becomes 24 frames, evenly spaced from its first to its last (all of them if it has
fewer), in `refs/<file>-frames/` when the experiment is made. A build gets the frames, not the video.

## The background process

`Store::start` starts the calling program again (`is_worker` in its `main` sees the hidden argument) as the worker of
one experiment, which runs a `Runner` to its end. It returns when the worker has answered, or with its error.

- `start`, `build_again` and `review` are requests. Each holds `starting` from before it looks at the stop until its
  worker has answered, so that two follow each other and a `stop` sees one whose worker holds nothing yet.
- A stop that comes after a request wins. A request carries the time it was asked for, `stop` writes its own into the
  file `stop`, also when nothing runs. A request from before it, or of the same moment, gives way. One that goes ahead
  removes the `stop` and keeps its time in `stopped-at`, so that an older request that comes late still gives way; both
  under `stop.lock`. A time more than a minute ahead of the clock is from before the clock was set back and counts as
  old. An empty `stop`, of an older program, counts by the file's time.
- **Nothing that a request asks for is changed before it is admitted.** Locks, in order: `starting` (the starter), then
  `lock` and `alive` (the worker), then `stop.lock`. Admission is the look at the stop with `starting` held, and by the
  worker with `lock` held, after its checks and once it has claimed the request (`admit` of `runner::start`). Only then
  are the recovery that a start does, the removal of what `build_again` builds anew, and the letting go of a review's
  reason done. (`build_again` of a run that a crash left `building` can still be refused after that recovery.)
- A review that is asked for is written with a reason ("Not started yet"), so no runner takes it up; admission removes
  the reason. `review` looks at the stop before it writes it. One that is refused later is removed; one that stayed, as
  while another program holds it or after its starter died, is removed by the next start, so that no `continue` pays
  for it. Until then, with no starter or worker at the benchmark, a read of the experiment leaves it out: it is no work
  left. The error of `review` says that it is unknown when its state cannot be read, or when it could not be removed and
  its worker may still take the request.
- A session is started only after a look at `stop` under `stop.lock` (`Work::launch`), which `stop` holds to write it.
- The answer is a `start-*` note that the starter makes empty. The worker claims it before it changes anything, by
  renaming it to `*.claim`, then fills it and renames it to `*.answer`. After 60 s the starter deletes a note that is
  not claimed: the one who comes first wins (both under `stop.lock`). A worker claims no note older than that, so one
  that the starter could not delete starts nothing either. A claimed one it waits for as long as the worker
  lives. An answer that is there and cannot be read for 5 s more is given up: then it is unknown whether it started. A
  worker works only once its answer is there (`ready` of `runner::start`), so "did not start" means that nothing is
  spent. It also ends without work when its starter is gone, a later `stop` is there, or its review was removed.
- `leave_out` starts nothing: with `starting` and `lock` held it writes the run `left-out`, then removes what its
  session left but the logs.

- Windows makes the worker through WMI (`Win32_Process.Create`, run by PowerShell: `detach.rs`). So it is in no job
  object and no process tree of its starter and holds none of its pipes: an agent's shell that ends all it started
  leaves it alone. A plain `CreateProcess` cannot promise that, breakaway or not.
- Its environment is the user's own (`CreateEnvironmentBlock`), plus `BENCH_*`, `BLENDER_EXE` and
  `BLENDER_BENCH_ROOT` of the starter. So a build is the same whoever asked: nothing of an agent's shell, such as
  `ANTHROPIC_*`, reaches it. A sign-in must be in `~/.claude`, `~/.codex` or in the user's own variables.
- It has no console; `stderr` goes to `worker.log`. It holds `alive` until its process ends, and keeps the PC from
  going to sleep by itself (the screen may go dark).
- `Store::stop` needs only the experiment's folder, no file in it, so a damaged one stops too. It writes `stop`, which
  every runner watches, and waits until `starting`, `lock` and `alive` are free, or a later start has removed the file,
  which it does only once they were. `idle` in the file says that nothing was at work: `was_stopped` is then false. Runs
  go back to `waiting`.
- A worker that dies frees its locks and takes its builds with it (job objects). The next request recovers its runs
  (`runner/recover.rs`).
- A start first asks of the frozen case, versions and reviewers what was asked when they were made, and refuses two run
  folders that Windows takes for one. Looking at such an experiment still works.

## Windows

The main app has the tray icon and one instance. `--window` is a window in a process of its own; without `--benchmark` it
shows the list, without `--screen` the results, or the runs while there are none. `--demo` goes with any of them.

Windows read the store, call `start` and `stop`, and write the owner's ranking and notes. Closing or quitting never
ends a benchmark, unless the user picks "Stop them and quit". Quitting, and closing a `--window`, asks before notes that could
not be saved are lost. Each visible window looks at the store once a second (`app/src/watch.rs`), at benchmarks at rest
every tenth time, and reads only what changed. One whose files do not read twice in a row is listed by its id, with what
is wrong, its folder, and "Stop" while it runs. "Continue" shows only while something is left that it goes on with: a
`lost` run has "Build again" and "Leave it out" instead, which ask first, and a review that used its 6 sessions "Ask for a
new review". A run that was cut and may still go on has the same two only in its menu and its details
(`bench::may_give_up`, read when these open or the benchmark changed). A start takes the time of the click that asked for
it, so that a stop after the click wins.

While a blind benchmark runs, `LiveScreen` (`app/src/screens/live.rs`) stands where its results would be: a tile for
each build, and under them how far the whole benchmark is. The tile of a build at work shows the latest render of its
model, what the agent does now and its time so far. Once the build is over (`viewport::is_over`) its model stands there
in 3D; its last render stays until that shows, or for good if there is no model (a model so far that shows there stays
too: see "Viewports in the window"). A click opens a tile large. The window
asks `Source::activity` and `Source::render` for it once a second, one look at a time, on a thread of its own, and only
while it is visible and that page or Runs is open: Stop, Continue and what else the user asks for never wait behind a
long log or a large render. What a look has not begun when the page is left is dropped, and a model that it measures is
given up. `Disk` keeps a `bench::Follower`
and a `bench::Renders` for each build at work, which only read, so the agent notices nothing. A render is decoded and
scaled there too, and the window holds it only in the size of its place. Nothing on the page moves but the short fade to
a new render, as builds are timed on the same PC. When the benchmark does not run, `HiddenScreen` stands there.

This page shows what the agents render, and the owner ranks these models later, so nothing on it may tell whose one is.
It never names a version, model, effort, build, run, file or path, shows no word of an agent, and tells no triangles,
size or cost, nor the time of a build that ended. Reading, writing and other commands are all "Working on files", as how
often a model does which could tell it (`words::blind_step`; Runs of a benchmark with names has the finer words).

One made by 0.1.0 built its versions in the order they were chosen (`Experiment::hides_order`: no `mixed` in its
`experiment.json`), so whose build is whose can be told by when it runs. While its names are hidden, the page shows no
agent and looks at no build: only the counts.

"Agent 2" is a place on the page, not a run. Every build gets its place when the page first shows, drawn by chance so
that it does not follow the order of the runs, and keeps it while the benchmark runs and is open there; one that is
left out has none. Places are only in the memory of the window (`live::Places`). What was seen of a build is kept by run
and start, so a look that comes back late is dropped when the same run is built again.

What the engine says of an error can name a run or a version. While the names of a benchmark are hidden, or it does not
read, the window tells its own words instead (`App::told`), and `stderr` has the rest. The list does not say of which
build a damaged file is either. What the engine only says aside (`aside!`), such as a file it could not remove, `bbench`
keeps to itself: it could name a run, and would garble the JSON on `stderr`. The background process logs it.

`bbench wait` names no run while names are hidden: it gives the counts by state, and neither the state nor a time of any
one run, as an agent that passed them on would tell the owner which "Agent 2" is which. `show` and `compare` give
everything, for the agent's own work.

Nor do the commands of the normal way pass on any text of the engine then, as a reason or an error names versions,
models, programs and the files of runs. `cli`'s `blind` gives one of a few fixed texts in their place, from what the
engine knows as a state (`lost`, a spent review, the status) and from the start of the reasons and errors it knows; all
others are "something else". Of several troubles it tells the most pressing kind, never the first in the order of the
runs. The summaries name no version ids, and `again` names no account where the versions do not all build on one.
`Store::hides_names` answers also for a damaged benchmark: blind, unless what still reads says that it is not.

What `plan` and `start` say of the versions they were given stays, as the caller chose them: it is the set, not which
result is whose. So does the reviewer's model and its warning in `review` and `wait`.

A run that is left out stays in the lists as "Left out" and counts nowhere. A version without any other run has no place:
it stands last in the ranking, and says so in Compare beside one result of each other version.

Notes that cannot be saved, because the files of the benchmark are damaged or its folder is gone, stay in memory until
the window closes, and are saved when the benchmark is back and its ranking is opened.

The theme is shared through `%LOCALAPPDATA%\blender-bench\theme.txt`
(the demo: `blender-bench-demo`), and so are the last choices: the reviewer (`reviewer.txt`), when the owner ranks
(`ranking.txt`) and how much quality counts (`quality.txt`).

The icon is `app/assets/icon.svg`, with drawings of its own for 16 to 48 px (`icon-<size>.svg`). After a change to one, run
`python tools/icon.py` and commit the `icon.ico` (exe and tray: `app/build.rs`) and PNGs (window: `main.slint`) it makes.

## Places

At most `limit` jobs run on the PC at once (`bbench limit`, 4; 1 to 8), over all experiments and processes: a build
takes a place, a review takes one for all its passes, a picture job takes one too, and only one picture job runs at a time. A place is a locked file in
`%LOCALAPPDATA%\blender-bench\` (`places.rs`), so Windows frees it when its process dies. A run without a place stays
`waiting` (a built one `built`) with "Waits for a free place"; `started` and its clock begin after. Places are not
given out in the order they were asked for. `BENCH_STATE_DIR` moves the folder, for tests.

## Which program

The model id says it (`providers.rs`): `claude-` runs in Claude Code, `gpt-` in Codex CLI, so a version file needs no
other field. `agent.rs` is the one `match` between them. `providers::MODELS` is what `bbench` offers.

## A build

- The program runs in an empty folder `%LOCALAPPDATA%\blender-bench\work\<random>\<random>`, moved into the run when it
  ends. The names and content never tell the version or that other runs exist, and `..` holds only the build's own
  folder. The parent goes with it, also after a crash.
- `work.txt`, of a run or a review, holds the two random names, then `recorded`, and nothing but such a folder under
  `work` is ever removed. Junctions and symlinks that the model left in it are never followed. When `work`, the work folder or its
  parent is one, nothing is made, gone on with, collected or removed through it: the run waits and names the link.
- Before the folder is made, its owner record says whose it is: the two random names, the file id of the benchmark
  folder (volume and number there, `files::file_id`), `created`, and the run or review. A record under another name
  than the one it says gives its folder to nobody. A benchmark whose folder or store was renamed, or moved on its drive,
  still has its work. A copy, a restored backup and a move to another drive do not. On a drive without file ids, such as
  exFAT, the record says store and benchmark id instead: it lets the benchmark go on while it is where it says, and a
  removal there is refused. Before the note and logs of a session are cleared, or its transcript is, every id that they
  name is kept in the record. The record goes once the folder and the program's record of each of these sessions are
  gone.
- A note can be a copy or damaged, so its folder is read, collected or removed only on proof (`noted_work`): the record
  gives it to this run or review; or the note is one of 0.1.0, which wrote neither record nor second line, and the
  program's record of a session that the run names is of work there. A copy of a whole run of 0.1.0 carries that proof.
- It holds the prompt's references in `refs/` and the frozen skills in `.claude/skills/` or `.agents/skills/`. The
  prompt comes on stdin: the case's `prompt.md`, a footer that depends on the case only, and `running-blender.md`, the
  same for all versions (Cycles on the GPU, small checks in EEVEE, how to run a script; nothing on modelling). The
  agent prompt is `agent.md` without its frontmatter, added to the program's own instructions.
- The whole shell of the owner's account, and no prompts for permission.
- Inherited `CLAUDE*`, `CODEX*` and `OPENCODE*` variables are removed, except those of the sign-in (`agent.rs`).
- The program runs in a Windows job object: all that it starts ends with the build, a stop, or the death of its runner.
  It is created suspended, so it can start nothing before it is in the job.
- Its time limit and the `seconds` of builds and reviews leave out the time the PC slept (`process.rs`).
- The model must write `out/model.blend` and `out/model.glb`: front towards -Y, standing on z = 0, textures packed.
- Nobody answers: a question from the model ends the build.

`Renders` (`renders.rs`) gives the latest render that a build at work made for itself, for a live look that tells
nothing of whose it is. It reads the run's work folder, on that proof and through no link, without `refs/`, `.claude/`
and `.agents/`, 4 folders deep, 5000 entries, no link followed. A render is a `.png` of at most 32 MB and no more pixels than 8K (its
header says, so none larger is ever decoded) with a `tEXt` chunk `RenderTime` before its picture data, as Blender
writes; textures and contact sheets have none. It does not disturb the build: a file is opened to read, shared for all,
and only for a moment (its head once per change, all of it once it has not changed for a second; one without its end
waits). A folder cannot be renamed while something in it is open, so at the end of a build `move_dir` may copy instead,
and removes with patience.

## Claude Code

`claude -p` (`claude.rs`).

- Only the frozen skills: `--setting-sources project` and `--strict-mcp-config` leave out the user's settings, skills and
  MCP servers, and `CLAUDE_CODE_DISABLE_BUNDLED_SKILLS`, `..._AUTO_MEMORY` and `..._CLAUDE_MDS` do the rest. Claude Code
  2.1.355 still lists its built-ins `doctor` and `plugin-authoring` in every version.
- Denied: the web, asking the user, and what reaches the owner's other sessions or the outside (messages, agent list,
  schedules, notifications, publishing).

## Codex

`codex exec --json` (`codex.rs`), for Codex CLI 0.180.0.

- Nothing of the owner's: `--ignore-user-config`, `--ignore-rules`, and no project docs or folders above
  the work folder. A review is also `--ephemeral`; a build's session is kept, to be gone on with, and `resume` refuses
  `--no-subagents` and `--no-read-memories`, so there the two are said as settings. The owner's skills in `~/.agents/skills` and `~/.codex/skills` and the PC's in
  `%ProgramData%\OpenAI\Codex\skills` are switched off by path, the bundled ones by a setting. They are looked for as
  Codex does: 6 folders deep, through links, not in hidden folders, 2000 folders per root; a folder that cannot be read
  refuses the session.
- No web search, subagents, memories, apps, plugins, hooks, browser or computer use, or image generation (`SETTINGS`
  and `OFF`). `--strict-config` refuses a setting that a later Codex does not know. Codex calls `-c` deprecated: if it
  goes, `gpt-` sessions halt until `codex.rs` is changed.
- The agent prompt is `developer_instructions`; the shell is `--dangerously-bypass-approvals-and-sandbox`.
- To check what a session would see, without a model: `codex debug prompt-input` with the same `-c` and `--disable`.

Where it cannot equal Claude Code:

- `$CODEX_HOME/AGENTS.md` and `AGENTS.override.md` cannot be switched off: no `gpt-` session starts while one of them
  has text.
- Codex's own instructions and tools differ. A build keeps `apply_patch`, the shell, `view_image`, a clock, readers for
  MCP resources (no server is configured) and, on Astra and Sol, a tool that sends the user a message.
- `view_image` is in the log without its path, so `outside` does not see the pictures it opened.
- Cost: Codex reports tokens. `codex/price.rs` has the list prices and the date they were read; a model that is not
  there has cost 0, which means unknown. Requests above 272,000 input tokens are priced too low.
- The time spent waiting for the model is not reported (0), and `turns` counts finished items other than reasoning.

Not seen in a real run yet, only in the docs and the binary: the events and `usage` of `--json`, the texts of errors and
refusals, whether `--output-schema` takes `minimum` and `maximum`, and the read-only sandbox on Windows.

## The prompt cache

A session reads its own earlier tokens from the provider's cache, at a fraction of their price. Builds of one version
also begin alike, but a request's tokens can be read from there only once it is answered:

- So a fresh build waits while another of its version has started and not yet answered (`runner/stagger.rs`): until
  that log shows work of the model, its build is over, or 60 s have passed since that build took its turn, its
  preparation included. It waits before its run gets to disk: it
  stays `waiting`, keeps its place, spends nothing and its clock does not run. Other versions and resumed sessions do not
  wait. This holds within one runner: two benchmarks do not see each other.
- A session gets no `DISABLE_PROMPT_CACHING*` or `FORCE_PROMPT_CACHING_5M` of whoever started the runner.
- A resumed part begins as the first did, so it reads it from the cache: Claude Code records the system prompt with the
  session, and the Codex options that are left out on resume say what the settings already say.
- `cached` of a run or a review is read from its logs: each request of Claude Code once, and the running total of a
  Codex thread.

## How a build ends

The log says it: for Claude Code its last `result` line (`result.rs`), for Codex how the last turn ended
(`codex/log.rs`).

- No error: `Built` if both files are there and start as their format does, else `Failed`. A file that is there but
  cannot be read now, as while another program holds it, is neither: after 2 s of tries the run stays `Building`, and
  the next start finishes it without a session.
- Out of time: `Failed`, and the time counts.
- The model's fault (context or turn limit, refusal, output limit): `Failed`.
- All else, usage limit, network, sign-in, API, a model the account or program does not have, an unknown error or no
  result: `Waiting` with a reason that names the program, and no other build of that program starts. Those of the other
  go on. A stop by the user also goes back to `Waiting`. Both keep the session, to be gone on with (below).

A session is paid for once:

- No session starts unless `Building` got to disk. After any state that cannot be written, no new session of either
  program starts; those at work go on.
- As soon as a session has ended, its numbers are saved, still as `Building`; then its files move into the run.
- The next start finishes a `Building` run whose session ended (saved numbers, or an end in the log): it moves the
  files and saves `Built` or `Failed`. If they cannot be moved, it says why and starts nothing.
- A run without `outcome.json` but with files of a session is finished the same way. If its log shows no end, the start
  refuses and deletes nothing.
- A work folder without that proof is not collected: the run is `lost`, and its reason names the folder.
- What a later start must not be without is on disk before a program is launched (`sync_all`, then a rename that is
  written through): the owner record and `session.txt`, with `none` and then the id. Nothing else is written so.

A build whose session did not end (a stop, a crash, power loss, a usage limit, a sign-in or network halt) goes on in
that session (`runner/session.rs`):

- `session.txt` holds the session's id and the seconds used before the last part, each on its own line. A note that is
  anything else, an id that is not a whole UUID (Codex's is empty until it said it), a time that is not a number from 0
  on, or `none` (below) with another time than 0 is damaged, which is treated as a missing one (below). Claude Code is given the id
  (`--session-id`), written there before the program starts. Codex makes its own and says it in `thread.started`,
  before its first request; it goes into the note as soon as the log has it. A note still without it, as after a power
  cut, is filled from the logs, else from the program's only record that is of the run's work folder: none or several is
  `lost`, and one that cannot be read and could be a second leaves that run waiting, and only that one. A look through
  all records waits 2 s in all for those that do not read. The id that Codex said is written again when the part ends.
  Before anything else of a try is on disk, the note says `none`, nothing is owed; the id takes its place right before
  the program is launched.
- The work folder stays where it is until the build ended. The next part is `claude -p --resume <id>` or
  `codex exec ... resume <id> -` with the same options, and a short prompt that only says that it was interrupted
  (`resume.md`). The logs of earlier parts are kept as `log.<n>.jsonl` and `stderr.<n>.log`; only the current one says
  how the build ended.
- `seconds` adds up the parts, and a part gets what is left of the case's minutes; with nothing left the run is
  `Failed`, "Out of time". After a crash the cut part counts up to the last write of its log, also while the run only
  waits because a file cannot be read; if the log cannot be looked at, the run stays `building`. `resumed` counts the
  parts after the first.
- A run is built afresh only on proof that nothing was spent. What is missing, cut or garbled is none, and neither is
  a quick end. The note says `none`; or the program did not start; or it was the first part, its log shows no work of a
  model and shows that the request was turned down (below). All else is gone on with if the id is sure, and is `lost`
  if not.
- Without a note, a run that holds anything of a try (files, a damaged note, a saved start, time or resume) is `lost`, as one from
  before sessions were kept. Two things spare it: proof that nothing was spent (never gone on with, and the request
  turned down, or "did not start" with an empty log), or logs that give one id, a record of it that is of the run's
  work folder and a known time used; then the note is written anew and the session is gone on with.
- A cut session that cannot be gone on with (no id, no work folder or one that is not surely the run's, the
  program keeps no record of it or knows no such session, or its record is not surely of the work folder) is `waiting` with `lost`. No start touches
  it: only `Store::build_again`
  (`bbench again`) removes what it left and builds it anew. It does the same for a cut run that is not `lost`, whose
  resumes may fail for ever. It first writes `none`, which gives the old session up, and removes only after that: what
  cannot be removed then is only said, and the new build removes the old files before it launches, or waits. A `lost`
  run whose note says `none` is one whose `again` could not be saved: the next start builds it.
- `Store::leave_out` (`bbench leave-out`) ends such a run without paying again, for good: it is `left-out`, which
  counts as ended and is in no ranking and no average. A version with all its runs left out has no place.
- When a build ended, is left out or is built again, the program's transcript of that one session is deleted: the
  records that were checked (below), and for Claude Code what else has the id's name in the same project folder, the
  transcript last. That folder goes too, if nothing is left in it and its name is the one that Claude Code gives to the
  work folder (every character but letters and digits as `-`; a name over 200 characters it cuts, and such a folder
  stays). They are under `projects/` of `CLAUDE_CONFIG_DIR` (`~/.claude`), and `sessions/` and `archived_sessions/` of
  `CODEX_HOME` (`~/.codex`). Stand-ins have these folders under `BENCH_STATE_DIR`.
- A damaged note or log could name a session of the owner's own work. So a session is gone on with or removed only on
  proof: there is a record (`<id>.jsonl`, a rollout), and each says it is of the run's work folder, by the first `cwd`
  in a Claude Code transcript or that of the `session_meta` line of a Codex rollout. The whole path is compared (case,
  slashes, `\\?\` and short names aside). Links are not followed. Without a record, or with one of another folder or
  none, a cut run is `lost` and the record stays. One that cannot be read now says nothing: the run stays `waiting`, the
  next start looks again, and nothing is removed. To go on with a session the logs must all say one id; clean-up takes
  every id that they name, each on this proof.
- What else the programs note about a session stays: Claude Code's `file-history/`, `tasks/` and `session-env/`, Codex's
  databases (id, folder, first prompt) and `session_index.jsonl`.

"Turned down" (`Part::unpaid`), for builds and reviews alike, is only what is recognized; anything else was paid for:

- Claude Code: it wrote every message itself (`<synthetic>`), one of them has the error `rate_limit`, `billing_error`,
  `authentication_failed`, `oauth_org_not_allowed`, `account_on_hold` or `model_not_found`, and `result` is an error
  whose `total_cost_usd`, four numbers of `usage` and numbers of every model in `modelUsage` are there and 0.
- Codex: the turn failed with no item but errors, and each `error` and `turn.failed` starts with one of `REFUSALS`
  (`codex/log.rs`, from the source of 0.180.0: usage limit, credits, spend cap, quota, plan, sign-in token, 401, a
  request that could not be sent). Or the log is empty and `stderr` says "Not logged in".

The numbers of a build that was gone on with are of all its parts, each counted once. Both programs report cost as a
running total of the session. Claude Code saves that total only when it ends by itself, so after a part that was killed
(stop, crash) its cost, turns and model seconds are unknown (0). Not seen in a real run yet: what `num_turns` and
`duration_api_ms` count in a resumed Claude Code session (taken to be of the part, and of the whole session).

`outside` lists absolute paths in the tool calls (of Codex: its commands, without the shell that runs them, and its file
changes) that are not in the work folder, Blender's folder, Windows, or a temp file of the run, after `..` is resolved.
It also lists relative paths that climb two folders or more (`../..`), read as if from the work folder; one folder up is
the private parent. It does not see what a script computes, or where a `cd` went.

## What a build does now

`Follower` (`live.rs`) tells it from the logs alone, those of earlier parts too, and never opens the work folder. A look
reads only the lines that are new, 32 MB of them at most, and holds no file open between looks: a longer log is caught
up with over the next looks. A line of more than 16 MB is skipped, and not read again. It gives the kind of the tool
call at work and of those that ended, without names or words of the model, which could tell a blind ranker whose result
is whose. A command runs Blender if it names the program and gives it an argument; one that starts Blender through a
script of its own counts as another command.

What it renders and models is read from its work folder, once a file has not changed for 1 s, and nothing there is held
open longer than it is read (`written.rs`). No link leads out of it: a file or folder is opened only if its path is
below the work folder by its text, and through no link from the folder above the work root on, also none that has taken
a place since it was found (`open_within`). Sharing all is not enough to stay out of the build's way: an open file keeps
Blender from saving over it without a backup, and the folders above from being renamed. So each is opened with an
opportunistic lock (`lent.rs`): when the build needs it, Windows holds the build until the app, which looks between two
pieces of 1 MB, has closed it, and that read is dropped. On a drive that grants none, as a share, it is read without
one; what another has locked or mapped to write is not read. A listing that a change in the folder cuts short is made
anew at once, a few times, before the longest of them counts.
`Renders` gives its latest render. `Models` gives its model so far: `out/model.glb`, else the newest other `.glb`,
256 MB at most, only a whole one, as long as its head says, with something to draw by its JSON (`glb.rs`), or the one
made of its `.blend` when that is newer (below). A `.glb` that cannot be shown does not count there, nor against a
`.blend`. The same bytes again are no new model. A session that goes on has the same folder, so what it had
written shows again. The app copies each model into a folder of its own in the temp folder, `blender-bench-models`, under
random names (`Snapshots`), and reads only that copy. A copy is removed when nothing shows it, all of them when the page
is left, the graphics card is lost or the app ends, and what a crash left at a later start. These reads run on a thread of
their own, so a long log or a large file holds up nothing that the user asks for.

### A `.glb` of the `.blend`

Agents save the `.blend` long before they export a `.glb`, so the app converts it (`convert.rs`, `blender/convert.py`).
The script is part of the program (`include_str!`) and written out for each conversion, so that the two always fit.

- **Which**: `out/model.blend`, else the newest `.blend`, 256 MB at most, not changed for 10 s, and saved more than 20 s
  after the `.glb` that shows was written, as agents save the one and export the other just after. A newer `.glb` that
  can be shown ends a conversion, and what is older than the model that shows never comes back.
- **When**: only while a page shows these models in 3D (`Source::allow_converting`); a build that is over, a page that
  is left, another benchmark that opens, a stop and the end of the app end it at once, also while a file is copied. At
  most one a minute per build, one Blender at a time for all windows (`blender.lock`), a build without a model first,
  then the one with the oldest. Builds that are alike come in an order that is drawn anew by each app, so that it says
  nothing of the runs.
- **The build does not notice it**: a copy is converted, in a folder of the app, by a Blender at idle priority with 2
  threads, no window, no graphics card and at most 4 GB, in a job object. A conversion that fails, gives nothing or
  takes 3 minutes is not tried again until the file changes, and nothing tells of it.
- **A `.blend` is not trusted**: `--factory-startup --disable-autoexec --offline-mode`, so none of its scripts runs.
  The script opens no file of the build for a texture: it asks the app, which copies those of the work folder, opened as
  above, 256 MB of one and 512 MB of all at most (`textures.rs`). Every other texture loses its path before anything is
  evaluated, so that nothing opens it. What is linked from other `.blend` files is removed. Blender itself reads linked
  libraries while it opens the file, and this is no sandbox: what else a `.blend` makes Blender read, as a font or a
  cache, is not looked at.
- **What is in it**: what a render shows, as plain meshes. Left out: cameras, lights, hidden and not rendered objects,
  reference pictures, and a floor or backdrop (a flat or so named part many times wider than the rest). Nothing is
  baked: a material made of nodes shows a texture, its vertex colours or a plain colour of its own. What is linked
  from other files and hair curves are not in it.

## Pictures

They start when no build of the experiment is left. Yaw 0 looks at the front, 90 at the model's left. One picture width per model, from its
bounding box, for all views and the turntable, so a wrong size does not change the picture; the size is in the checks.
Orthographic, grey surroundings, three suns that turn with the camera, EEVEE, `Standard` view transform. 768 px views,
512 px turntable at pitch 10. A render shows what the file renders, without its cameras and lights; a boolean cutter
drawn as wire or box is left out too.

`photograph.py` exits 3 when the model's files are at fault (the run is `Failed`, with the reason in `shots/broken.txt`).
Any other failure leaves the run `Built`, and the next start tries again.

## The live viewer

`crates/viewer` draws `.glb` files into RGBA pixels, for 1 to 18 viewports at once. It knows neither the window nor
`bench`; the window only shows its pixels.

- **What it draws**: glTF's metal and roughness materials with all their textures, vertex colours, cutouts, see-through
  surfaces and clearcoat, a rigged or animated model at rest. Not shown: animation, points and lines, the lights and
  cameras of the file, and extensions that it does not know. A file that requires one, such as Draco, is an error. A
  texture that cannot be used (missing, damaged, of an unknown format such as KTX2, in another file, or with no room
  even at the smallest size) is left out: the material shows its plain colour factor, light grey where only the texture
  knew the colour. Only unusable geometry is an error.
- **Framing**: that of `photograph.py`, orthographic and with the `pitches` of the case, so a viewport at yaw 35 and
  pitch 25 shows what the flat picture shows. `camera.rs` repeats its `framing`: change both together. A `Camera` holds
  no size of a model, so one state shows all models equally large.
  `Camera::filling` gives the camera that shows a model as large as its viewport allows: `Outline` holds how far its
  points reach at each tilt, as the bounding box of a round thing is mostly empty.
- **Light**: a studio made in the shader (`studio` of `shader.wgsl`), nothing in a file. Its key, fill and rim stand
  where the suns of `photograph.py` do and turn with the camera, but they are softboxes, as metal needs something to
  mirror. Key and rim cast shadows; crevices and the ground under the model are darker. Colours as in `Standard` up to
  0.8, then a soft end instead of clipping.
- **Threads**: `show` says what all viewports want and returns at once. It replaces the last ask, so a drag never queues
  pictures. One thread draws and gives every event; three of the lowest priority read, unpack and upload, first what
  shows nothing yet. A load that nobody wants any more ends at its next step. While nothing moves nothing is drawn or
  asked of the card, and after 5 seconds what the pictures are drawn on is let go.
- **Memory**: the viewer takes about 2 GB on the card (`BUDGET`). The models shown share seven eighths of it equally;
  those not shown stay until the room is needed, the longest unseen going first. A texture is at most about 3 times as
  wide as the shorter side of its viewport, times the zoom, and smaller if the share is too small. A model comes in the
  size for a small viewport and is loaded again when a large one or a zoom needs more.
  - A load and a match take their room before they begin, beside what is loaded and what the pictures are drawn on, and
    wait while there is none. A load takes its share twice (what stays, and what is on the way to the card), and less as
    soon as its file says how large it is; one that only asks for another size is guessed from the model that is there.
  - When no other is under way, a model that shows nothing yet, one that has to become smaller and a match go ahead
    however much they take: the total may then be over the budget by that one, but something always moves on.
  - That counts the card. On the way there a load also holds its file, its meshes and each picture in full size, so
    of the files over 64 MB (`LARGE`) only one is loaded at a time, and of all pictures over 4096 x 4096 only one is
    unpacked at a time. What is smaller loads beside them.
- **Updates**: a view that asks for another model with `update: Some(time)` says that it is a newer version of the one
  shown there, in a file of its own. The old one stays until the new one is ready, also if that never happens, and then
  turns into it. With `None` it is another model: plain swap; with a time of zero the new one takes over once it is
  ready. An update during another goes on from what is on the screen: two turns at most run at once, a third waits for
  the first to end, and only the newest counts. `Drawn::model` tells whether the new one shows yet. The caller gives the camera for the new model only; `Lens` derives that
  of the old.
  - **One movement for all**: a wave runs up through what changed (`Wave` in `morph.rs`, repeated in `shader.wgsl`:
    change both together). Where it passes the shape changes, and the new surface comes close behind it, over the old
    one, which goes only when it is hidden: so nothing is see-through that should not be. If only the surface changed
    the model stands still and just the surface comes, a little faster. What did not change does not move.
  - **What changed** is judged by what is seen (`change.rs`): the old surface in the new shape is drawn beside the new
    one from six sides, and the two are compared by the means of small squares. Another order of the vertices, names or
    another encoding of a picture are no change, and the new version then takes over without a movement. These pictures
    are 384 pixels wide, which the squares of 8 need to see a small change, and have no finer edges.
  - **Places**: `matching.rs` finds for every vertex of each version its place on the other one, as they share no vertex
    and no name: the nearest surface that looks the same way, smoothed so that neighbours stay together. A piece that
    fits elsewhere after a shift goes there as a whole. One that has nothing like it in the other version grows out of
    it or shrinks into it, solid all the time; if it is far from it, it goes with the piece that it touches.
  - **Pace**: how far it is follows from the clock alone, so a late picture is never a slower movement. Matching runs on
    a thread that loads, and what it made is let go at the end.
- **Files**: read whole and closed before anything in them is looked at, so a benchmark can be removed while its models
  are shown. `forget` also waits for one that is being read. Nothing in a file is trusted (`glb.rs`): each offset is
  checked, there are limits for the numbers, triangles and pixels in it, and no file that it names is opened: with
  a buffer in another file it is refused, a picture there is left out.
  - **The limits bound the work**, not only the result: each visit of a node, a primitive or a morph target is charged,
    so a small file cannot have the same asked for millions of times, and sizes are checked before anything is made of
    them. The heads of its pictures are read up to 1 GB in all. Triangles without area or around a place with more than
    1000 corners get no tangents, as `bevy_mikktspace` recurses over them; a match that has to look through too much
    lies on each other gives up, and the new version just takes over.
  - `Outline::read_until` ends a measurement that nobody wants any more.
- **Errors**: `Failed` is one model, and the others go on. `Lost` is the graphics card (none, only a software one, or
  lost while drawing) and the end of this viewer: the window shows the flat pictures. The text of an error tells
  nothing of the file and may stand in a blind ranking; `detail()` may name what is in it and must not.

`cargo run --release -p viewer --example measure -- <folder> <a.glb> ...` writes pictures and prints times, without a
window. `--example morph -- <folder> <a.glb> <b.glb> ...` does so for an update.

### Viewports in the window

`app/src/viewport.rs` puts these models on a screen: on the user's own ranking, on Compare and on the page of a blind
benchmark that runs. That page shows the model of a build at work as soon as there is one (`viewport::building`), its
own `.glb` or one made of its `.blend`, and
each newer one in its place: the one before turns into it, or just gives way if Windows is set to show no animations.
Until the new one is drawn, the one before stays, and also when it cannot be shown (`State::is_update` knows that a
model takes the place of another). When the build is over its own model takes over,
unless it is the same bytes. If that one cannot be shown, or the build ended without any, the last one of the build at
work stays, marked "So far", until there are flat pictures, and for good if there are none. Without a graphics card, and
with names shown (Runs), there are renders only.
Its `.slint` side is `Viewport { arranged, slot }` (`app/ui/viewport.slint`), with what these screens share:
`ModelGrid` places many, `ModelAngles`, `ModelButton`, `ModelHelp`, `NamePlate` and `MarkPlate` lie on one, and
`ReferenceLarge` stands beside them. Only one screen has the viewports at a time (`Arrangement`). To use them on another:

1. `viewport::opened` when another benchmark opens there: every camera goes back to the start, as it does from the page of
   one at work to another screen.
2. Place `Viewport`s with the slots 0, 1, 2… Each tells its own size, with the arrangement it is written for
   (`arranged`): one that is going away or lies hidden may still speak, and is not heard. With `seen: false` it is not
   drawn. In something
   that scrolls set `scrolls`, so that the wheel zooms only with Ctrl; if a click does something, set `acts`.
3. `viewport::arrange` with the screen's `Arrangement`, then `viewport::show(app, runs, ahead)`: which run stands in
   which slot, and which may come next, as their models are loaded already. Give only runs that are over
   (`viewport::is_over`), or with a model so far (`viewport::building`): the models of the former are read at once, and
   an open file would be in the way of a build. Call it again at each change; what stays is not drawn anew.
4. Give `viewport::wants` to `App::want` with the other pictures of the screen, and call `viewport::draw` when pictures
   came.
5. `viewport::look_again` when builds may have a model that had none. Say in `App::draw` when the screen is there:
   otherwise it calls `viewport::left`, which lets go of the models.
6. Extend `App::camera_moved` if something else on the screen follows the camera, as the reference does.
   `viewport::key` handles the keys.

- **A camera for each run**, kept by its folder while its benchmark is open, so it stays between tiles and the large
  view, between results, and when a newer model takes over. From the page of a benchmark at work to the ranking none is
  kept: there all start in the same whole view (`viewport::arrange`). Drag, wheel and double click move the camera of
  that model; the keys that of the one used last (else the first in sight), which the reference and its flat pictures
  follow. The angle buttons turn all that show, each at its own zoom and place, and Home takes all back to the start. On
  Compare and in the ranking with several results, `Turn together` gives all the angle of the one used last and turns
  them as one; zoom and place stay each one's own. It holds while the app runs.
- **What a camera keeps**: angle, zoom (from where the model fills its own viewport, so large and small show the same
  part of it) and where the middle of the model is in the picture. So a turn leaves the middle where it is, wherever a
  drag or a zoom at the pointer put it. Zooming out brings it back to the middle, and it is there again when the model
  fills the viewport.
- **Flat pictures**: until a model is drawn, the picture of the nearest angle stands at the same place in the same
  size. It stays when the model cannot be shown, and for all when the viewer is `Lost`. Neither says why on the screen.
  `viewport::show_picture` puts the pictures of one angle there, those a reviewer sees, until the models are turned.
- **Threads**: `App::draw_models_with` says how to start the viewer; it starts with the first `show`. Its pictures come
  on its own thread, are copied there and wake the window once for all that came. `Outline::read` and `forget` run off
  the UI thread. The models of finished builds are read and let go on a queue of their own (`App::work_on_models`), in
  order, so a stop or a start never waits for a model file; reads that nobody needs any more, as the screen was left,
  are skipped. Before a benchmark is removed its models are forgotten, as an open file would stop the removal.
- **Tests** have no graphics card: without `draw_models_with` pictures show, and `Stand` (`app/tests/ui/support.rs`)
  stands in for the viewer. Ignored tests use the real one: in `app/tests/ui/rank_pictures.rs` pictures of the ranking
  and the time from a drag to the finished frame, with `BENCH_REAL=<id>` and `BLENDER_BENCH_ROOT` for a real benchmark
  (a copy: they write to it); in `app/tests/ui/viewport_pictures.rs` pictures of the running page, Compare and
  the ranking with several results, of every benchmark in `BLENDER_BENCH_ROOT`, a blind one that is not over as if it
  ran.

## Reviews

A review is asked for by `NewExperiment.review` (written as `review-1` when the experiment is made) or `Store::review`
(a finished benchmark only). Each one adds a folder; none is overwritten. The same runner does them after the pictures,
once every run has ended, one at a time (`runner/review.rs`). A stop, a halt or a crash leaves it `Waiting` with a
reason; only `Store::start` goes on with it and keeps the passes done, unless it is spent. The runner that `Store::review` starts does the
reviews that wait without a reason. A review that halts does not hold back the next one, but after a usage limit or the
like no further session of that provider starts in this runner. A benchmark whose runs all failed gets `Done` with no
scores and no session.

- **Three passes**, one after another, each a fresh session over all runs with pictures. A run's score is the mean.
  A pass is done when its `pass-<p>.json` holds its marks, whatever `review.json` counts. When the state cannot be
  written, no further session starts.
- **Blind** (`review/blind.rs`): a folder with random names like a build's, holding `reference/<view>`, the case's
  other pictures in `refs/` (all of the frozen case: a junction, symlink or other reparse point anywhere in `refs/`
  refuses the case, at `case add`, at a start and before a pass; `case add` also refuses a source file that is itself a
  link, but not one in a linked folder), and `<letter>/` with the views and the turntable frames at yaw 40, 140, 220 and 320 that no
  view is within 10 degrees of. Letters and their order are random in each pass. The copies are numbered, so that no
  two source names fall on one file. Every picture is decoded and written
  anew as JPEG, because Blender puts the path of the .blend into its PNGs, and all pictures of a pass go into one
  request. The prompt (`review/prompt.md`) holds the case's prompt and each result's size and triangles: nothing about
  versions, models, skills, times or costs.
- A Claude session is as a build's, but `--restricted --tools Read --permission-prompts none` and no bypass, so it can
  read inside its folder and nothing else. It answers through `--json-schema`.
- A Codex session can open nothing: the pictures are attached (`--image`) in the order the prompt lists them, the shell
  and `view_image` are off, the sandbox is `read-only`, and it answers through `--output-schema`. It still has
  `apply_patch` (the sandbox refuses its writes) and the MCP resource readers (no server is configured).
- An answer that does not fit (`review/answer.rs`) is asked for once again, then the review waits.
- **`MOST_SESSIONS`, 6, over the whole life of a review.** `review.json` counts a session in `sessions` before it starts,
  and none starts when that cannot be written. One that halted and whose log shows no work of a model at all is given
  back (`Part::unpaid`); in doubt it counts. At 6 the review is spent, unless a log still holds the answer of a missing
  pass: nothing starts it again, and no worker is started for it alone. Each session has log files of its own, and `cached` counts all. A `review.json` without the
  count is of an older program, whose passes done again wrote over their logs: if it is not done, it counts as spent.
- **A paid answer is not bought again.** Which run is behind which letter is written to `pass-<p>.letters.json`, beside
  the log and never in the reviewer's folder, before the session starts. Before a pass gets a new session, a finished
  one of it whose marks never got to `pass-<p>.json` gives them, also when all 6 are used. An answer that does not fit
  loses its letters and is not read again, and letters that do not name exactly the runs that are scored are skipped.
  The sessions of a pass are those that any of its files names, also after a gap, and a new one is numbered above them
  all. While a log cannot be read, the review waits. Sessions of an older program have no letters.
- A session that did not finish, as after a refusal or a full context, is not tried again. 30 minutes
  at most per session.
- The ranking is a pure function (`figures::ranking`); its rules are in `docs/AGENT-GUIDE.md`, "What a score means".
- One session sees all pictures. A real reviewer has seen 46; past about 40 results they may not fit, and a pass would
  have to score in groups.

## The owner's ranking

`Judgement` in `judgement.json` (`judgement.rs`), one per benchmark. Only the window writes it, through `Store`; `bbench`
only reads (`notes`).

- `Store::judge` draws the letters of the results (those with pictures) once and keeps them, so that a restart shows
  the same ones. It needs every run ended.
- Every write takes `judgement.lock` and gives a greater `changed` (Unix milliseconds). A save that was read before
  the last write is refused, so that one window cannot drop the text of another.
- `labels` is the list of the letters. In a file with grades it is at `letters`, and `labels` is a text that says to
  open it with 0.2.0: 0.1.0 and 0.1.1 drop what they do not know when they write, but cannot read a text there, so they
  show the benchmark as damaged and write nothing. A file with grades and a list at `labels` is read too (a preview of
  0.2.0 wrote it); the window writes such files anew when it first looks at the store (`Store::protect_grades`), which
  reads nothing else of the benchmark and names no run or version when it cannot.
- `grades` holds the owner's grade of each graded result: `run` and `grade`, a whole number from 1 to 10 (`GRADES`), in
  the order of the letters. A save refuses another number, a run without a letter and a run named twice. A grade can
  be changed or taken back until the ranking is submitted.
- With grades the store derives `order` from them at each write (highest first, the same grade a tie) and does not use
  the given one, and `submit_ranking` needs a grade for every lettered result. A draft with only an order, made before
  there were grades, is taken over by its first grade: places are not turned into grades. Taking back the last grade
  leaves no order.
- A judgement without grades, such as one made before (the field is then missing), keeps its `order`: it is saved,
  submitted and ranked as before, and takes no grades once submitted.
- `save_judgement` keeps `ranked`, `blind` and `skipped` as stored. After `submit_ranking` the grades, the order and the
  letters are fixed; notes stay editable. `skip_ranking` shows the names without a ranking, and saves the grades and
  notes given to it in the same write.
- `NewExperiment.human_first` (in `experiment.json`): `Experiment::hides_names` is true from the start, as the first
  pictures come early, until the owner ranked or skipped; both need all pictures. The window and `bbench` then hide who
  is who, and the review's scores. No process waits for the owner: it is only this state. When every build failed,
  nothing is hidden.
- With `human_first` the order of the versions is drawn anew for each round (`freeze::run_order`), so that the first
  builds seen are not those of the first versions, and `mixed` says so. A round still has every version once and is begun before the next.
  `Experiment.runs` is in that order; `bbench` lists runs round by round with the versions in their own order.
- The screen is `app/src/screens/rank.rs` (`--screen rank`). While names are hidden, every screen that would tell
  them reads `Data::revealed`, which is empty then. In its place stands `LiveScreen` while the benchmark runs, which
  shows the agents without names ("Windows"), else `HiddenScreen`.
- It has four views: One (a large model and its grade), Side by side (two), Overview (all) and, once names show,
  Versions (the mean grades and the notes on each version). It opens at the first result without a grade; a first grade
  goes on to the next one without, a changed grade stays. The strip below holds all results, the best first
  (`rank/order.rs`). Finish needs a grade for each. A ranking made before there were grades shows its places and cannot
  be changed.
- While names are hidden nothing on the screen may tell whose a result is: only letters, no size, time or number of
  triangles, and no error text of a model.
- Grades and notes save themselves 0.8 s after the last change and when the screen is left (`rank/keep.rs`). When
  another window saved first, `rank/merge.rs` joins both, each grade and each text for itself; one that both changed
  waits for the owner's choice, and nothing is written over before. While a grade waits for that choice, or the grades
  are not those the owner said yes to, they cannot be submitted. When the screen is left while a choice is open, both
  texts are kept, but of two grades the stored one stays. What could not be saved, and each grade that waits, is kept
  in the window for each benchmark until its ranking is opened again; before the window closes on it, it asks.
- `figures::human_ranking` orders the versions by their mean grade and then by the wins of their results over those of
  the others; without grades by the wins alone. The rules are in `docs/AGENT-GUIDE.md`, "notes". It is never mixed with
  `figures::ranking`.

## Removing a benchmark

`Store::remove_experiment` (`remove.rs`), which only the window calls. It takes the folder `experiments/<id>` and what
belongs to it outside: its work folders, the programs' records of the sessions that are still kept, and for Claude Code
the project folders of those work folders that are then empty. Cases, versions, the skills repo and other benchmarks
stay.

Which work folders are its own is said by the owner records (above, "A build"), never by a note alone: a note can be a
copy, and a later try or review pass writes over it. In this order:

1. What earlier removals left is finished or undone, by their journals and nothing else.
2. It takes `experiments/.holds/<id>.hold` alone, until the end. Every start, stop, review request, `leave_out` and save
   of a ranking or note holds it shared, and waits while a removal has it. A removal waits for none of them: it refuses,
   also when another removal is at it, or anything holds a lock in the benchmark's folder (a runner, its process that
   has not ended, an older program).
3. It lists what goes, each with its file id: the parents of the work folders whose record names this benchmark folder,
   the session records that are proven to be of one of them (above, "A damaged note or log"), and the project folders
   that Claude Code gives to their paths. No work folder may be behind a link.
4. The list is written to a journal in `removals/`, on disk before anything is touched.
5. Each listed thing but the project folders is renamed to `.removing-<id>-<time>-<n>` where it is. Then all in these
   and in the benchmark's folder is listed and opened with the right to delete, which changes nothing on disk: so what
   the permissions refuse, or a program stands in or holds, is found now. A program that runs can be opened like that
   and still not be deleted, so each file is also opened to write; where that is refused anyway, as for a read-only
   one, Windows is asked who uses it. On a drive that cannot say, such a file is taken as unused.
   A project folder that will be empty once these are deleted is looked at in the same way.
   With the rights of a backup switched on, as over ssh, a folder that nobody may list passes this look.
6. `experiments/<id>` is renamed to `experiments/.removing-<id>-<time>`. This takes it out of every list in one step,
   as no id starts with a dot, and decides the removal. When this, the look or a rename before it fails, all is renamed
   back and the journal dropped: the removal is refused and nothing has changed. The error names what is in the way, of
   a blind benchmark (`hides_names`, also a damaged one) by its name alone, as its path would tell the version; the log
   has the path.
7. Only now is anything deleted: the work folders, the session records (of each the transcript last), the empty project
   folders, the owner records that still give their folder to this benchmark, the renamed folder and the journal. Of
   each only what still has the listed file id, with no link from `work` or the program's folder down to it; anything
   else is left and named. It stops at the first that cannot be deleted, so that the proof of a session outlasts what
   depends on it, and the journal stays.

A removal that a crash or an error cut short is taken up by its journal. Where the benchmark folder is, told by its file
id, says how far it got. Under the removal's name it was decided, and the rest is deleted; under any other, all is
renamed back. A link with that name is not the folder. Found nowhere, the journal goes if nothing that it lists is still aside, and else nothing is touched and
the error says what is where. The next removal, and a window when it first lists the benchmarks, take up every journal;
a start, stop, review request or save only renames back what its own benchmark's left, and so never waits for a
deletion. While that cannot be done, every such request and removal of that benchmark is refused, so that no session
passes for gone; so it is while a journal cannot be read and a work folder of the benchmark is aside under its name. A
`.removing-` folder without a journal is not touched. A link in the place of a benchmark is removed alone.

What can stay:

- A work folder that no record gives to the benchmark, and its sessions' records: work of 0.1.0 or of a record without
  a file id, which the message names as long as a note does; and work whose benchmark is gone and was copied, restored
  or moved to another drive, which nothing names. `again` and `leave_out` too leave a folder without the proof above,
  as every review folder of 0.1.0. The owner may delete them in `work`.
- A session record that is not surely of its work folder, and a project folder of Claude Code whose name it cut or
  made of another spelling of the path.
- The journal of a removal whose benchmark folder is not found, and what it lists.
- What the programs note beside their records, as after every build (below).

## Environment

`BENCH_SKILLS_REPO` (read only for a benchmark with a version that has skills; it wins over the folder chosen in
Settings, which is kept in `skills-repo.txt` in the state folder for the windows and `bbench`; default
`D:\Project\blender-dev-agents`), `BLENDER_EXE` (default Blender 5.3 in Program Files), `BENCH_CLAUDE` and `BENCH_CODEX`
(stand-ins for `claude.exe` and `codex.exe`, to try the runner without a model), `BLENDER_BENCH_ROOT` (the folder with
`cases` and `versions`; without it, the nearest one over the exe, the source it was built from or the current folder:
`Store::find`), `BENCH_STATE_DIR` (for tests: it takes the place of `%LOCALAPPDATA%\blender-bench`, so places, limit,
work folders and the window's choices are its own, as is the window's single instance; autostart is left alone.
`BENCH_CLAUDE` and `BENCH_CODEX` must then be full paths of files that are neither the real program nor called
`claude.*` or `codex.*`).

`tools/build.ps1` puts `bbench.exe` and `blender-bench.exe` into `E:\tools\blender-bench` (or `-To <folder>`), also while
they run. They stay together: `bbench open` starts the window beside it.

