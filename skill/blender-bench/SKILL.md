---
name: blender-bench
description: Benchmark or compare Blender skills, agents or models. Use when the user wants to know whether an edit of the Blender skills, another commit of them, another Claude or GPT model or another effort makes better 3D models, or faster or cheaper ones; to run a modelling case several times; or to read, compare or stop such benchmarks.
---

# blender-bench

The tool is `E:\tools\blender-bench\bbench.exe` (call it by this path). It prints JSON; errors go to stderr
with exit code 1. It gives one modelling case to several versions (model, effort, state of the skills), builds each
1 to 5 times and renders all results alike. A blind review by a model can score the results, and `ranking` orders
the versions by quality and time.

## Spending rules

- Every build is a real session on the user's account (`claude-` models: Claude allowance; `gpt-` models: ChatGPT
  plan), and a review is 3 more sessions, up to 6 when answers do not fit or a session is interrupted. The 6 are for
  the review's whole life, also across `continue`; after them only a new review goes on. Start only what the user
  asked for.
- Run `plan` first and tell them the number of builds, the longest time, the review sessions, both as planned and at
  most (`review_sessions`, `review_sessions_most`), and whose account (`spends`). `models` lists the models.
- The smallest useful test first: 2 versions, 1 build each.
- Compare versions within one benchmark and one review only. A score is one model's opinion of the pictures: where
  `close` is true, do not call one better. Without a review, say the ranking is your own judgement.
- If `warning` is set, tell the user: the reviewer may favour its own model.
- Never stop or continue a benchmark that you did not start (`by` in `list`).
- A cut build goes on in its own session with `continue`. A run with `lost` true cannot: `again <id> --run <run id>`
  pays for a new build, so ask the user first. It also takes a cut run that `continue` fails on every time.
  `leave-out <id> --run <run id>` ends such a run unpaid: it counts for nothing, for good; also only on their word.

## The owner's own ranking

The owner can grade the results blind, from 1 to 10, and write notes, in the window.

- `start ... --human first` when the owner wants to rank before they know who made what; else leave it out.
- `wait` exit 5 (`waits-for-owner`): tell the owner that the results wait for their ranking, and end your turn.
- While `human` is `waiting`, never tell the owner which result or version is whose, or which is better. `wait` then
  gives only `counts`, no `runs`: do not tell them the time or state of a run from `show` either.
- `notes <id>` reads their ranking and notes. Only when the owner asks for it. The versions are ordered by their
  `mean_grade`; a ranking made before there were grades has none, and goes by `wins`.
- While `human` is `waiting`, a `reason` or an error says only what kind of trouble it is and the next command. `show`
  says more, and may tell which version is which: use it to fix the trouble, and do not pass that on.

## A normal run

`cases` and `versions` list what can be chosen. Then, in PowerShell:

```powershell
$bb = 'E:\tools\blender-bench\bbench.exe'
& $bb plan --case <case> --versions "<a>,<b>" --builds 1
& $bb start --case <case> --versions "<a>,<b>" --builds 1 --by <your name>   # prints the id, returns at once
& $bb wait <id>                                                             # exit 4: call it again
& $bb show <id>                                                             # times, costs, checks, picture paths
& $bb compare <id> --view <view> --out <file.png>                           # then open the picture
& $bb review <id> --by <your name>                                          # if the user wants scores; then wait
& $bb ranking <id>                                                          # places, scores, notes
```

`plan` and `start` take `--reviewer <model>` to have it reviewed by itself; `reviewers` lists them.
`wait` exits 0 when finished, 3 when it stands still (`reason` says why; `continue <id>` goes on), 4 after 5
minutes (`--minutes n`) and 5 when only the owner is awaited. The benchmark runs in the background and survives your command and your session.

## The rest

New cases and versions, skills before and after an edit, all fields and troubleshooting: `& $bb guide`.
