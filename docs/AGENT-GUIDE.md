# bbench: the guide for agents

blender-bench gives one Blender modelling task (a **case**) to several **versions** (a Claude model, an effort and a
state of the Blender skills), builds each 1 to 5 times, renders every result with the same cameras and keeps times,
costs and pictures. One such run is a **benchmark**. `bbench` does all that the window does, without a window.

```powershell
$bb = 'C:\bs\bs-projects\blender-bench\bin\bbench.exe'     # PowerShell: & $bb list
```

In bash: `/c/bs/bs-projects/blender-bench/bin/bbench.exe list`. Always the full path; never cargo. If it is missing,
ask the owner to run `tools\build.ps1`.

## Spending: read this first

**Every build spends the owner's Claude allowance.** Versions × builds real Claude Code sessions, each with the whole
time limit of the case at most.

- Start only what the owner asked for. `plan` first, and tell them the number of builds and the longest time.
- The smallest useful test first: 2 versions × 1 build. More builds only when the difference matters and they agree.
- A stopped or failed benchmark has already spent what it built.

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
  "minutes_per_build": 10, "longest_minutes": 20, "places": 3, "versions": [ ... ] }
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
                  "averages": { "done": 2, "failed": 0, "cost_usd": 0.12, "triangles": 1632.0,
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

## Commands

| Command | Does | Prints |
| --- | --- | --- |
| `cases` | the cases | `root`, `cases[]`: `id`, `title`, `minutes`, `dir`, `prompt`, `views[]` (`name`, `yaw`, `pitch`, `reference`) |
| `case add <id> --title --minutes --prompt <file> [--view name:yaw:pitch[:picture]]... [--ref <file>]...` | copies the files into a new case; never over one | `case` as above |
| `versions` | the versions | `versions[]`: `id`, `title`, `model`, `effort`, `skills`, `file` |
| `version add <id> --title --model --effort --skills none\|working-copy\|<commit>` | a new version; never over one | `version` as above |
| `commits [--limit n]` | commits of the skills repo, newest first (20) | `repo`, `commits[]`: `hash`, `date`, `subject` |
| `plan` + options of `start` | checks and counts, starts nothing (`--by` not needed) | the fields of `start` without `id`, `dir` |
| `start --case --versions "a,b" --builds 1-5 [--parallel 1-4] [--title] --by <name>` | makes the benchmark and starts it (`--parallel` is 2) | `id`, `dir`, `case`, `versions[]`, `builds_per_version`, `parallel`, `builds`, `minutes_per_build`, `longest_minutes`, `places` |
| `list` | all benchmarks, newest first | `root`, `experiments[]` (summary), `damaged[]`: `id`, `error` |
| `show <id>` | everything of one | see below |
| `wait <id> [--minutes n]` | waits until finished, standing still, or n minutes (5; 0 looks once) | summary, `result`, `runs[]` |
| `stop <id>` | stops it, returns when its processes are gone | summary |
| `continue <id>` | does the runs that are left, after a stop, a usage limit or a crash | summary |
| `compare <id> --view <name>\|--turn <degrees> [--runs "a,b"] --out <file.png>` | reference and results of one angle in one picture | as above, `turn` instead of `view` |
| `open [<id>] [--screen runs\|compare\|averages]` | shows the window to the owner | `exe`, `arguments`, `pid` |
| `limit [1-8]` | jobs at once on this PC | `limit`, `in_use`, `default`, `most` |
| `guide`, `--help` | this text, the command list | text |

The id of a run is `<version>-<n>`, such as `try-working-2`.

**Summary** (`list`, `stop`, `continue`, `wait`, and in `show`): `id`, `title`, `by`, `created` (Unix seconds),
`case_id`, `version_ids`, `status`, `reason`, `running` (a process works on it now), `counts` (`all`, `waiting`,
`building`, `built`, `photographing`, `done`, `failed`), `dir`.

`status`: `running`, `finished` (every run is `done` or `failed`), `stopped` (someone ran `stop`), `stands-still`
(no process and not finished; `reason` says why).

**`show`** adds `parallel`, `case` (the frozen one), `versions[]` with `averages` (`done`, `failed`, `seconds`
{`average`, `fastest`, `slowest`}, `cost_usd`, `triangles`; `null` before there is a value) and `runs[]`: `id`,
`version`, `number`, `state`, `reason`, `started`, `elapsed_seconds` (while building), `seconds`, `model_seconds`,
`cost_usd`, `turns`, `checks`, `outside`, `dir`, `model_blend`, `model_glb`, `pictures` (`null` until `done`).

A run's `state`: `waiting` → `building` → `built` → `photographing` → `done`, or `failed`.

### Exit codes

| Code | Meaning |
| --- | --- |
| 0 | done; for `wait`: `result` is `finished` (some runs can be `failed`: look at `counts`) |
| 1 | error, on stderr |
| 3 | `wait` only: `result` is `stands-still` (also after a `stop`); read `reason` |
| 4 | `wait` only: `result` is `time-up`; it still runs: call `wait` again |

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

- The PC has `limit` places (4). A build takes one, a picture job takes one, and only one picture job runs at a time
  on the whole PC. A run without a place is `waiting` with "Waits for a free place", and its clock has not started.
- Give your name with `--by`. **Never `stop` or `continue` a benchmark that you did not start**: check `by` in `list`.
  There is no stop-all.
- Do not change `limit` unless the owner asks; it holds for everyone.

## What the numbers mean

- `seconds`: the whole build, from the start of Claude Code to its end. `model_seconds`: the part spent waiting for
  the model. `turns`: its steps.
- `cost_usd`: at list price, also on a subscription.
- `triangles`, `objects`, `materials`, `textures`, `non_manifold_edges`, `size` (metres: width, depth, height):
  measured on what renders. More triangles is not better.
- `outside`: paths outside the work folder that the log shows. Not empty: the build may have seen something it should
  not; read the run's `log.jsonl` before you trust it.
- Averages count builds that ended, also failed ones. 1 to 5 builds are a small sample.
- **Compare versions within ONE benchmark.** Times of separate benchmarks depend on what else the PC did.
- **There is no quality score yet.** Look at the pictures (`compare`, several views and turns) and say that your
  ranking is your judgement.
- Every picture is framed to its model, so the size of a model does not show there: read `size`.

## Troubleshooting

| What you see | What to do |
| --- | --- |
| `stands-still`, "You've hit your limit" or a sign-in or API reason | Nothing started after it. Tell the owner; `continue` when it is solved. |
| `stands-still`, "Its background process ended early" or "Interrupted" | A crash or a restart of the PC. `continue`. |
| "Waits for a free place" for a long time | Others build. `limit` shows `in_use`; wait. |
| A run `built` with "The pictures failed" | Read `photograph.log` in the run's `dir`; `continue` tries again. |
| A run `failed` | `reason` says why. `log.jsonl` and `stderr.log` in its `dir` say more; `work/` holds its scripts. |
| "the background process ..." from `start` | The benchmark exists: `continue <id>`. `worker.log` in its `dir` may say why. |
| "The folder with the cases and versions was not found" | Set `BLENDER_BENCH_ROOT` to the blender-bench checkout. |

**Environment.** The background process and its builds get the owner's own user environment, not your shell's:
`ANTHROPIC_*`, `CLAUDE*` or `OPENCODE*` of your session do not reach them. Of your shell only `BENCH_*`,
`BLENDER_EXE` and `BLENDER_BENCH_ROOT` are passed on.
