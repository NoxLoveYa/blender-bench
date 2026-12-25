# bbench: the guide for agents

blender-bench gives one Blender modelling task (a **case**) to several **versions** (a Claude or GPT model, an effort and a
state of the Blender skills), builds each 1 to 5 times, renders every result with the same cameras and keeps times,
costs and pictures. One such run is a **benchmark**. A **review** by a model that does not know who made what
scores the results, and a **ranking** orders the versions by quality and time. The owner can also rank the results
themselves and write notes ("The owner's ranking"). `bbench` does all that the window does, without a window, except
writing that ranking and those notes. Only the owner removes a benchmark, in the window.

```powershell
$bb = 'E:\tools\blender-bench\bbench.exe'     # PowerShell: & $bb list
```

In bash: `/e/tools/blender-bench/bbench.exe list`. Always the full path; never cargo. If it is missing,
ask the owner to run `tools\build.ps1`.

## Spending: read this first

**Every build and every review spends one of the owner's accounts**: a `claude-` model runs in Claude Code on the Claude
allowance, a `gpt-` model in Codex CLI on the ChatGPT plan. A benchmark is versions × builds real sessions, each with
the whole time limit of the case at most. A review is 3 more sessions of the reviewer's model, up to 6 when answers do
not fit or a session is cut off, each of which looks at every picture of every result (30 minutes at most each). Measured once, 4 results with Fable 5.2:
about 3.5 minutes and $3.2 at list price.

- Start only what the owner asked for. `plan` first, and tell them the number of builds, the longest time, the review
  sessions, both numbers (`review_sessions`, 3, and `review_sessions_most`, 6), and which account each goes to
  (`spends`). The most holds for the whole life of a review: after its 6th session nothing starts another, only a new
  review does. A session that the program turned down before the model did anything (usage limit, sign-in, a request that
  could not be sent) is not counted; one that ended in a way that does not show this is.
- Ask for a review only when the owner wants one. A second review costs as much again.
- The smallest useful test first: 2 versions × 1 build. More builds only when the difference matters and they agree.
- A stopped or failed benchmark has already spent what it built.

## Models

`models` lists the ones to offer: Fable 5.2, Opus 5.6, Sonnet 5.6, Haiku 5.5 (`claude-`) and GPT-6.3 Astra, GPT-6.2
Sol, GPT-6.1 Terra, GPT-6 Luna (`gpt-`). Each takes the efforts `low`, `medium`, `high`, `xhigh` and `max`. Any other
full id that starts with `claude-` or `gpt-` works too, for a version or a reviewer; other ids are refused.

A `gpt-` build gets what a `claude-` build gets: the same prompt, references, time limit and frozen skills, a shell
without questions, and no web. Not all can be equal (`docs/ARCHITECTURE.md`, "Codex"):

- Codex reports tokens, not money: `cost_usd` is worked out from them at list price. It is `null` for a model without
  a known price, which does not mean free.
- `model_seconds` of a `gpt-` run is 0 (unknown), and the two programs count `turns` differently.
- `outside` does not see pictures that Codex opens itself.
- Builds and reviews of `gpt-` models do not start while `~/.codex/AGENTS.md` (or `AGENTS.override.md`) has text:
  Codex would add it to every session.

## The output

Every command prints one JSON document on stdout. An error is `{"error": "..."}` on stderr with exit code 1. Only
`--help` and `guide` print text. Paths are absolute, so you can open the pictures. Ids are letters, digits, `-`, `_`
and `.`. Quote lists (`--versions "a,b"`): some shells split them otherwise.

## A worked example

The question: did an edit of the skills (not committed yet) make the crate better? The output below is from a dry run
with a stand-in for Claude, so its times and costs mean nothing. Paths are shortened to `...`.

**1. What is there.**

```powershell
& $bb cases
& $bb versions
& $bb commits --limit 3
```

```json
{ "repo": "D:\\Project\\blender-dev-agents",
  "commits": [ { "hash": "f481c32", "date": "2026-12-24", "subject": "feat(characters): shoe guide ..." },
               { "hash": "4b14dec", "date": "2026-12-24", "subject": "docs(render): the flicker filter ..." } ] }
```

**2. A case and two versions**, if the ones you need are not there.

```powershell
& $bb case add try-crate --title "Try: wooden crate" --minutes 10 --prompt C:\tmp\prompt.md --view "front:0:0:C:\tmp\reference-front.png" --view three-quarter:35:25
& $bb version add try-committed --title "Opus 5.6, committed skills" --model claude-opus-5-6 --effort high --skills 4b14dec
& $bb version add try-working --title "Sonnet 5.6, skills as they are now" --model claude-sonnet-5-6 --effort high --skills working-copy
```

(To compare skills only, give both versions the same model and effort.)

**3. Plan, then start.**

```powershell
& $bb plan --case try-crate --versions "try-committed,try-working" --builds 2
```

```json
{ "case": "try-crate", "builds": 4, "builds_per_version": 2, "parallel": 2,
  "minutes_per_build": 10, "longest_minutes": 20, "places": 3, "human_first": false, "versions": [ ... ],
  "spends": [ { "account": "Claude allowance", "builds": 4, "review_sessions": 0, "review_sessions_most": 0 } ] }
```

```powershell
& $bb start --case try-crate --versions "try-committed,try-working" --builds 2 --by my-agent-name
```

```json
{ "id": "1798102697-try-crate-2", "dir": "...\\experiments\\1798102697-try-crate-2", "builds": 4, ... }
```

It returns at once. The builds run in a background process that goes on when your command or session ends.

**4. Wait.** Repeat until `result` is not `time-up`.

```powershell
& $bb wait 1798102697-try-crate-2                  # at most 5 minutes
```

```json
{ "id": "1798102697-try-crate-2", "result": "time-up", "status": "running", "running": true,
  "counts": { "all": 4, "done": 0, "failed": 0, "building": 1, "waiting": 3, "built": 0, "photographing": 0 },
  "runs": [ { "id": "try-committed-1", "state": "building", "reason": "", "seconds": 0.0, "elapsed_seconds": 2 },
            { "id": "try-working-1", "state": "waiting", "reason": "Waits for a free place", ... } ] }
```

**5. Read the results and look at the pictures.**

```powershell
& $bb show 1798102697-try-crate-2
& $bb compare 1798102697-try-crate-2 --view front --out C:\tmp\front.png
```

`show` (trimmed):

```json
{ "status": "finished",
  "versions": [ { "id": "try-committed", "skills": "4b14dec",
                  "averages": { "done": 2, "failed": 0, "cost_usd": 0.12, "cost_known_of": { "known": 2, "ended": 2 }, "triangles": 1632.0,
                                "seconds": { "average": 30.5, "fastest": 30.4, "slowest": 30.6 } } } ],
  "runs": [ { "id": "try-committed-1", "state": "done", "seconds": 30.6, "outside": [],
              "checks": { "triangles": 1632, "objects": 2, "materials": 2, "textures": 1,
                          "non_manifold_edges": 0, "size": [1.0, 1.0, 1.0] },
              "model_blend": "...\\runs\\try-committed-1\\out\\model.blend",
              "pictures": { "views": { "front": "...\\shots\\front.png" }, "turn_dir": "...\\shots\\turn" } } ] }
```

`compare` (trimmed). Open `out` and read it left to right, row by row; the labels are in the JSON, not in the picture.

```json
{ "out": "C:\\tmp\\front.png", "width": 2592, "height": 512, "cell": 512, "view": "front", "skipped": [],
  "pictures": [ { "row": 0, "column": 0, "kind": "reference", "view": "front", "path": "..." },
                { "row": 0, "column": 1, "kind": "result", "run": "try-committed-1", "version": "try-committed", "path": "..." } ] }
```

**6. Review and rank.** (Or give `start` the option `--reviewer claude-fable-5-2`: then it is reviewed by itself once
all pictures are there.)

```powershell
& $bb review 1798102697-try-crate-2 --by my-agent-name     # returns at once
& $bb wait 1798102697-try-crate-2                          # waits for the review too
& $bb ranking 1798102697-try-crate-2
```

```json
{ "id": "1798102697-try-crate-2", "review": "review-1", "quality_share": 75.0, "warning": null,
  "reviewer": { "model": "claude-fable-5-2", "effort": "high" },
  "ranking": [
    { "place": 1, "version": "try-committed", "score": 77.5, "close": false,
      "quality": 70.0, "speed": 100.0, "seconds": 30.5,
      "runs": [ { "run": "try-committed-1", "failed": false, "quality": 71.2, "spread": 4.0,
                  "shape": 7.5, "joins": 6.5, "materials": 7.0, "details": 7.1,
                  "notes": [ "B, view front: the lid stands proud of the box.", "...", "..." ] }, "..." ] },
    { "place": 2, "version": "try-working", "score": 77.188, "close": true,
      "quality": 77.5, "speed": 76.25, "seconds": 40.0, "runs": [ "..." ] } ] }
```

Read it as: `try-working` looks better (77.5 against 70) but takes longer, and with quality at 75 % of the score the two
are too close to call. `--quality 100` ranks by quality alone.

## The owner's ranking

The owner grades each result from 1 to 10 in the window, where they are letters (A, B, ...), and writes what is better
and worse about each result, each version and the whole. Only the owner writes it; `bbench` only reads it. It stands
beside the model's `ranking` and is never mixed into it. Rankings made before there were grades have only an order.

`start --human` picks one of two modes:

- `later` (the default): nothing waits. The owner ranks and writes notes whenever they like, or never. Use it unless
  the owner wants to judge first.
- `first`: the benchmark waits for the owner's blind ranking, so that neither the names nor the reviewer's scores sway
  them. Use it when the owner says they want to rank before they know who made what. Do not tell them which result is
  whose, also not while it builds.

Waiting is only a state on disk: no process runs and no place is taken. Builds, pictures and a review asked for go on
as usual.

`human`, in `list`, `show` and every summary: `waiting` (names are hidden: the owner has yet to rank), `none`, `draft` (notes, grades or
an order, not submitted), `ranked`, `skipped` (they chose to see the names without ranking).

While `human` is `waiting` (from the start with `--human first`, until the owner has ranked or skipped):

- Once the builds, the pictures and a review asked for are done, `wait` returns at once with `result` `waits-for-owner` and exit code 5. Tell the owner that the results wait for
  their ranking in the window (`open <id>` shows it), and **end your turn**. Do not wait in a loop.
- `ranking` and `notes` refuse. `show` gives no review scores.
- `wait` gives no `runs[]`, only `counts`: the owner watches the builds in the window without their names, and a time or
  a state of one run would tell which is which. Do not pass on per-run data from `show` either. The run id for `again`
  or `leave-out` is in `show` (`lost` is true).
- No summary has `version_ids`, and `again` gives a `note` in place of `spends` when the versions do not all build on
  one account.
- `show` and `compare` still name runs and versions, for your own work, and say so in `note`. **Never tell the owner
  which result or version is whose, or which is better**, and do not show them files or pictures that say it.

A `reason` (of the benchmark or a review), and an error about the benchmark (also `damaged` of `list` and `stop`), is
then one of these fixed texts, which name no run, version, model or program, and say what to do next. Each ends with
"`bbench show <id>` says more, and may tell which version is which." When several troubles are there, the first of
this table is told:

| The text starts | It is |
| --- | --- |
| "A build was cut off and needs a decision" | a `lost` run |
| "A review used all its sessions" | a review that needs a new one |
| "A program that builds or reviews cannot go on" | such as a login, a usage limit, the network, or a program that does not start |
| "Something else went wrong" | anything else, also a damaged file |
| "Stopped with `stop`" | |
| "Its background process ended early" | a crash or a restart of the PC |
| "Only a review is left" | |
| "It waits its turn" | no trouble: it starts by itself |

A command that fails can also say "Something works on it now", "It is unknown whether it started", "Its processes did
not end in time" or "That run cannot be built again or left out", and before a text of a review "No review was started"
or "A review is asked for, but its start failed". "The owner has not ranked the results yet" is said as ever, and so
is what is wrong with the options you gave.

A damaged benchmark that does not read counts as blind, unless its ranking file says that the owner ranked or skipped,
or its `experiment.json` says that it was never blind.

### `notes <id>`

Read the notes only when the owner asks you to.

```json
{ "id": "...", "title": "Do the new skills make a better crate?", "human": "ranked",
  "ranked": 1798103000, "blind": true, "skipped": null,
  "ranking": [ { "place": 1, "version": "try-working", "title": "Sonnet 5.6, skills as they are now", "wins": 100.0,
                 "mean_grade": 8.0 },
               { "place": 2, "version": "try-committed", "title": "Opus 5.6, committed skills", "wins": 0.0,
                 "mean_grade": 5.0 } ],
  "order": [ [ "try-working-1" ], [ "try-committed-1" ] ],
  "letters": [ { "letter": "A", "run": "try-working-1", "version": "try-working", "grade": 8 },
               { "letter": "B", "run": "try-committed-1", "version": "try-committed", "grade": 5 } ],
  "overall": "B has no grain, A does.",
  "versions": [ { "version": "try-working", "title": "Sonnet 5.6, skills as they are now",
                  "better": "Clean joins.", "worse": "" } ],
  "runs": [ { "run": "try-committed-1", "letter": "B", "version": "try-committed",
              "title": "Opus 5.6, committed skills", "better": "", "worse": "The lid stands proud of the box." } ] }
```

- `order`: run ids, the best first, one list for each place (two in a list are a tie). With grades it follows from
  them, the same grade being a tie. In a ranking without grades, runs left out of it share the place below the last one
  named.
- `ranking[]`, best first: `mean_grade` is the mean of the grades of the version's results, a failed run counting 0 (so
  it can be below 1); `null` in a ranking without grades. `wins` is 0 to 100, the share of comparisons that the
  version's results won against results of other versions; a tie counts half, and a failed run loses to every result
  that has pictures. With grades the higher `mean_grade` goes first and `wins` breaks a tie, so a version can stand
  above one with more wins; equal in both, they share a `place`. Without grades `wins` alone decides. A `left-out` run
  counts nowhere, and a version with no other is not listed.
- `letters[]`: what the owner saw under which letter; their notes may use the letters. `grade` is the owner's grade of
  that result, 1 to 10, or `null` in a ranking without grades.
- `overall`, `versions[]` and `runs[]` hold the notes; only those with text are listed. `title` is the version's.
- `blind`: the ranking was made while the names were hidden.
- Grades and an order that are not submitted are never shown: `order` and `ranking` are empty then, and every `grade`
  is `null`. Saved notes are shown after a ranking or a skip, and in `later` mode also without one.

## Commands

| Command | Does | Prints |
| --- | --- | --- |
| `cases` | the cases | `root`, `cases[]`: `id`, `title`, `minutes`, `dir`, `prompt`, `views[]` (`name`, `yaw`, `pitch`, `reference`) |
| `case add <id> --title --minutes --prompt <file> [--view name:yaw:pitch[:picture]]... [--ref <file>]...` | copies the files into a new case; never over one | `case` as above |
| `models` | the models to offer | `models[]`: `id`, `title`, `provider` (the program), `account`, `efforts` |
| `versions` | the versions | `versions[]`: `id`, `title`, `model`, `effort`, `skills`, `file` |
| `version add <id> --title --model --effort --skills none\|working-copy\|<commit>` | a new version; never over one | `version` as above |
| `commits [--limit n]` | commits of the skills repo (the owner chooses its folder in the window's Settings), newest first (20) | `repo`, `commits[]`: `hash`, `date`, `subject` |
| `plan` + options of `start` | checks and counts, starts nothing (`--by` not needed) | the fields of `start` without `id`, `dir` |
| `start --case --versions "a,b" --builds 1-5 [--parallel 1-4] [--title] [--reviewer <model>[:<effort>]] [--human first\|later] --by <name>` | makes the benchmark and starts it (`--parallel` is 2; no review without `--reviewer`; `--human` is `later`) | `id`, `dir`, `case`, `versions[]`, `builds_per_version`, `parallel`, `builds`, `minutes_per_build`, `longest_minutes`, `places`, `human_first`, `reviewer`, `review_sessions` (3 or 0), `review_sessions_most` (6 or 0), `spends[]` (`account`, `builds`, `review_sessions`, `review_sessions_most`), `warning` |
| `list` | all benchmarks, newest first | `root`, `experiments[]` (summary), `damaged[]`: `id`, `error` |
| `show <id>` | everything of one | see below |
| `wait <id> [--minutes n]` | waits until finished (reviews too), only the owner is awaited, standing still, or n minutes (5; 0 looks once) | summary, `result`, `runs[]` (not while `human` is `waiting`), `reviews[]` |
| `stop <id>` | stops it, returns when its processes are gone; works on a damaged one too. A `start`, `continue`, `again` or `review` called before it starts nothing, also one that has not got that far | summary; of a damaged one only `id`, `status` (`stopped`), `running` (false), `damaged` (what is wrong) |
| `continue <id>` | does the runs and reviews that are left, after a stop, a usage limit or a crash; a cut build goes on in its own session. Not a `lost` run, nor a review that used its 6 sessions without three usable answers | summary |
| `again <id> --run <run id>` | builds a `lost` or cut run anew, which spends one more session, then does what else is left. Only on the owner's word, and only while nothing works on the benchmark | summary, `spends[]` (the account that pays; see "While `human` is `waiting`") |
| `leave-out <id> --run <run id>` | ends a `lost` or cut run without paying for it again: it is `left-out`, for good, and counts for nothing. Spends and starts nothing. Only on the owner's word, and only while nothing works on the benchmark | summary |
| `reviewers` | the reviewers to offer | `reviewers[]`: `model`, `title`, `account`, `effort`, `default`; `review_sessions`, `review_sessions_most` |
| `review <id> [--reviewer <model>[:<effort>]] --by <name>` | asks for a review of a finished benchmark, returns at once (default: Fable 5.2, effort `high`; any full `claude-` or `gpt-` model id works) | `id`, `review`, `reviewer`, `review_sessions`, `review_sessions_most`, `warning` |
| `ranking <id> [--review <review id>] [--quality 0-100]` | ranks by the newest review that is done, or the one given; quality is 75 % of the score unless said | `id`, `review`, `reviewer`, `quality_share`, `warning`, `ranking[]` (below) |
| `notes <id>` | the owner's ranking and notes, when the owner asks for them | above |
| `compare <id> --view <name>\|--turn <degrees> [--runs "a,b"] --out <file.png>` | reference and results of one angle in one picture | as above, `turn` instead of `view` |
| `open [<id>] [--screen runs\|compare\|ranking\|rank]` | shows the window to the owner; `rank` is the screen where they rank and write notes | `exe`, `arguments`, `pid` |
| `limit [1-8]` | jobs at once on this PC | `limit`, `in_use`, `default`, `most` |
| `guide`, `--help` | this text, the command list | text |

The id of a run is `<version>-<n>`, such as `try-working-2`.

**Summary** (`list`, `stop`, `continue`, `wait`, and in `show`): `id`, `title`, `by`, `created` (Unix seconds),
`case_id`, `version_ids` (not while `human` is `waiting`, except in `show`), `status`, `reason`, `running` (a process works on it now), `counts` (`all`, `waiting`,
`building`, `built`, `photographing`, `done`, `failed`, `left-out`), `human`, `dir`.

`status`: `running`, `finished` (every run is `done`, `failed` or `left-out`, and every review asked for is done or used its 6
sessions, which `reason` then says of the newest one),
`waits-for-owner` (the same, but with `--human first` and the owner has not ranked or skipped), `stopped` (someone ran
`stop`), `stands-still` (no process and not finished; `reason` says why).

**`show`** adds `parallel`, `human_first`, `has_notes` (the owner wrote some), `note` (only while `human` is
`waiting`), `case` (the frozen one), `versions[]` with `averages` (`done`, `failed`, `seconds`
{`average`, `fastest`, `slowest`}, `cost_usd`, `cost_known_of`, `triangles`, `cached`; `null` before there is a value) and `runs[]`: `id`,
`version`, `number`, `state`, `reason`, `started`, `elapsed_seconds` (while building), `seconds`, `model_seconds`,
`cost_usd`, `turns`, `resumed`, `lost`, `cached`, `checks`, `outside`, `dir`, `model_blend`, `model_glb`, `pictures` (`null` until
`done`).

A run's `state`: `waiting` → `building` → `built` → `photographing` → `done`, or `failed`. A lost or cut one that the owner gave up is `left-out`.

A build that was cut off (stop, crash, power loss, usage limit, sign-in or network) stays `waiting`, and `continue`
goes on in the same session, so what it spent is not paid twice. `resumed` counts how often. A run with `lost` true is
one whose session cannot be gone on with: **ask the owner before `again`**, since it pays for a whole new build.
`again` also takes a cut run that is not `lost`, for one that `continue` fails on every time. When the owner does not
want to pay for either again, `leave-out` ends it. A build is started afresh by `continue` only when it is certain that
its session spent nothing. A session without a sure id, without a record kept by its program, or whose record is not
surely of this run's work folder, is `lost`.

`cost_usd` of `averages` is over the builds with a known cost only: `cost_known_of` {`known`, `ended`} says how many of
the ended builds those are.

**`reviews[]`** (in `wait` and `show`, newest last): `id`, `reviewer` {`model`, `effort`}, `state` (`waiting` →
`reviewing` → `done`), `reason`, `passes` (done, of 3). `show` adds `by`, `started`, `sessions` (counted, of 6), `seconds`, `cost_usd`, `cached`, `warning`,
`dir` and `scores[]`, empty until the review is done and while `human` is `waiting`: `run`, `shape`, `joins`, `materials`, `details`, `quality`,
`spread`, `notes[]` (one of each pass). Failed and left-out runs have no score.

**`ranking[]`**, best first: `place` (from 1; equal scores share one), `version`, `score`, `close`, `quality`, `speed`,
`seconds` (average build), `runs[]` (the score fields and `failed`; a failed run has only `run`, `quality` 0, `failed`).
A `left-out` run is not among them and in no average; a version with no other run is not ranked.

`warning` is a sentence when the reviewer's model is one of the compared models and the versions do not all use the same
model: it may favour its own work. A version whose every build is `left-out` is not compared, so it does not count here.
Else `null`.

### Exit codes

| Code | Meaning |
| --- | --- |
| 0 | done; for `wait`: `result` is `finished` (some runs can be `failed`: look at `counts`) |
| 1 | error, on stderr |
| 3 | `wait` only: `result` is `stands-still` (also after a `stop`); read `reason` |
| 4 | `wait` only: `result` is `time-up`; it still runs: call `wait` again |
| 5 | `wait` only: `result` is `waits-for-owner`: tell the owner and end your turn |

Your shell tool may end a command after 2 to 10 minutes. Keep `--minutes` below that and call `wait` again. A killed
`wait` harms nothing.

## Writing a good case

- **A precise prompt**: what to model, its size in metres, the style, the parts that must be there, what is textured,
  any triangle budget. Vague prompts measure luck. Do not mention file names or the delivery: `bbench` adds that.
- **A reference picture per angle** you want judged, given with that view (`--view "front:0:0:C:\...\front.png"`,
  png or jpeg). Yaw 0 looks at the front, 90 at the model's left side; pitch is above the horizon, -90 to 90. More
  material (other pictures, a video: mp4, webm, mov) goes in with `--ref`; a build gets 24 frames of a video.
- **An object the skills were not tuned on.** A case that was used to write the skills shows that they remember it.
- **A time limit** that a good build fits in; running out of it counts as `failed`.
- A case cannot be changed with `bbench`. Make a new one with another id.

## Comparing two versions of the skills

Same case, same model, same effort; one version with `--skills <commit>` (before), one with `--skills working-copy`
(your edits). What a benchmark uses is **frozen when `start` runs**: the case, the commit, and the skills and
`agents/blender.md` as they are on disk at that moment. Later edits do not reach it, not even on `continue`. To test
a newer edit, `start` again: a `working-copy` version file stays valid. `none` is the model alone.

## Several agents at once

- The PC has `limit` places (4). A build takes one, a review takes one, a picture job takes one, and only one picture
  job runs at a time on the whole PC. A run without a place is `waiting` with "Waits for a free place", and its clock has not started.
- Builds of one version do not start together: the others are `waiting` with "Waits for the first answer of another build
  of its version", for a minute at most, so that they read its first tokens from the prompt cache. Their clock has not
  started either.
- Give your name with `--by`. **Never `stop` or `continue` a benchmark that you did not start**: check `by` in `list`.
  There is no stop-all.
- Do not change `limit` unless the owner asks; it holds for everyone.

## What the numbers mean

- `seconds`: the whole build, from the start of Claude Code or Codex to its end. `model_seconds`: the part spent
  waiting for the model. `turns`: its steps.
- `cost_usd`: at list price, also on a subscription. `null`: unknown, not free.
- `cached`: the share, 0 to 1, of all input tokens that came from the provider's prompt cache, over all parts or sessions.
  `null`: unknown, as of a Codex session that was cut before its first turn ended. 0.8 to 0.9 is normal for a build,
  about 0.75 for a review. **Near 0 with many turns means that caching does not work: tell the owner before you start
  more builds**, as each then costs several times what it should.
- Of a build that was gone on with (`resumed` above 0), `seconds`, `model_seconds`, `cost_usd` and `turns` are sums
  over its parts, without the pauses between them. A Claude Code build that was stopped or crashed has no known cost,
  turns or model seconds, as that part never reported them.
- `triangles`, `objects`, `materials`, `textures`, `non_manifold_edges`, `size` (metres: width, depth, height):
  measured on what renders. More triangles is not better.
- `outside`: paths outside the work folder that the log shows. Not empty: the build may have seen something it should
  not; read the run's `log.jsonl` before you trust it.
- Averages count builds that ended, also failed ones. 1 to 5 builds are a small sample.
- **Compare versions within ONE benchmark.** Times of separate benchmarks depend on what else the PC did.
- Every picture is framed to its model, so the size of a model does not show there: read `size`.
- Without a review there is no quality score: look at the pictures (`compare`, several views and turns) and say that
  your ranking is your judgement.

## What a score means

A review is three fresh sessions. Each sees the reference and every result that has pictures, under letters of its own,
with their size and triangles. It gives four marks from 0 to 10: shape and proportions, joins and clean construction,
materials and colours, small details (10: cannot be told from the reference; 5: recognisable with obvious faults; 0:
missing).

- A pass's `quality` is (40 % shape + 20 % joins + 25 % materials + 15 % details) × 10. A run's score is the mean of
  the three passes; `spread` is the highest minus the lowest.
- A version's `quality` is the mean over its runs; a failed run counts 0. `speed` is 100 × the fastest version's
  average time / this one's (times count all ended builds, also failed ones; 0 when all of them failed). `score` is 75 % quality and 25 % speed.
- `close` is true when the gap in score to the version above is less than 2 points, or less than the standard error of
  the difference of their qualities (from how far the runs and the passes are apart) times the quality share. Do not
  call such a pair ranked.

**What it does not mean.** It is one model's opinion of rendered pictures: it does not test the files (textures in the
GLB, topology, how it works in a game). Scores of different reviews, reviewers or benchmarks are not comparable. A
version whose builds all failed gets 0 for quality and for speed. Read the `notes` and look at the pictures before you
conclude. If a note names a result by a letter, `pass-<n>.json` in the review's `dir` says which run had it in that pass.

## Troubleshooting

While `human` is `waiting`, the reasons and errors named here are only in `show`; the others give the fixed texts above.

| What you see | What to do |
| --- | --- |
| `stands-still`, a `reason` that starts "Claude Code:" or "Codex:" (usage limit, sign-in, network, a model the plan or the program does not have) | No further build of that program started; the other's went on. Tell the owner; `continue` when it is solved. |
| A run `lost`, "Its session was cut off and cannot be gone on with" | `continue` leaves it. Tell the owner why and ask: `again <id> --run <run id>` pays for a new build, `leave-out <id> --run <run id>` ends it unpaid, for good. |
| "Codex cannot be told to skip ...AGENTS.md" | Tell the owner: the file must be moved away while GPT models run. Then `continue`. |
| `stands-still`, "Only a review is left" | Every build has ended, as after `leave-out`. `continue` does the review, which spends its sessions. |
| `stands-still`, "Its background process ended early" or "Interrupted" | A crash or a restart of the PC, or a disk that could not be written. `continue`: a build whose session had ended is finished, not built again. |
| `continue` fails: a run "is built but cannot be finished" | Its files could not be moved, or another program holds one. Close it or remove what the error names, then `continue`. |
| A run `waiting`, "The program's record of its session cannot be read now" | Another program holds that transcript. Close it, then `continue`. |
| `continue` fails: "outcome.json is missing" | The run's state was lost and its log shows no finished session. Tell the owner: only moving the run's folder away builds it again. |
| `continue` fails and names a case, a version or two runs | The benchmark's frozen files are damaged. Tell the owner. |
| "Waits for a free place" for a long time | Others build. `limit` shows `in_use`; wait. |
| A run `built` with "The pictures failed" | Read `photograph.log` in the run's `dir`; `continue` tries again. |
| A run `failed` | `reason` says why. `log.jsonl` and `stderr.log` in its `dir` say more; `work/` holds its scripts. |
| A review `waiting` with a reason | A usage limit, sign-in or network problem (the other reviews of that program do not start either), a stop, a session that ended early, as after a refusal, or "The reviewer's answer does not fit". Only `continue` goes on with it: it keeps the passes done and tries every review that is not done and has sessions left. Asking for a new `review` does only the new one. The logs are in the review's `dir`. |
| A review says "None of its 6 sessions is left" (also one that an older version started and did not finish) | `continue` does nothing for it. Tell the owner; ask for a new `review` only when they want one. |
| A review `waiting`, "An answer that is paid for cannot be read" | Another program holds its log. `continue` later; no new session is bought for it. |
| `review` fails: "No review of ... was started" | `continue` pays for nothing of it. Ask again if the review is still wanted. |
| `review` fails: "It is unknown whether review-... is asked for" | Look with `show` before you ask again: one that is not listed was not started. |
| `start` or `continue` fails: "it was stopped while it started" | Someone ran `stop` after it was called. `continue` only if it should run after all. |
| "the background process ..." from `start` | The benchmark exists: `continue <id>`. `worker.log` in its `dir` may say why. |
| "The folder with the cases and versions was not found" | Set `BLENDER_BENCH_ROOT` to the blender-bench checkout. |

**Environment.** The background process and its builds get the owner's own user environment, not your shell's:
`ANTHROPIC_*`, `CLAUDE*`, `CODEX*` or `OPENCODE*` of your session do not reach them. Of your shell only `BENCH_*`,
`BLENDER_EXE` and `BLENDER_BENCH_ROOT` are passed on.
