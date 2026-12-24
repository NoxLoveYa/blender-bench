# How blender-bench works

It gives the same Blender case to several versions (a Claude model, an effort and a commit of the skills), up to five
times each, then renders every result with the same cameras. `crates/bench` does the work and knows no UI. `app` is the
window (native-ui-kit). They share the types in `crates/bench/src/model.rs` and the calls in `lib.rs`.

## Files

```
cases/<id>/case.json, prompt.md, refs/     tracked
versions/<id>.json                         tracked
blender/photograph.py                      checks and renders one result
experiments/<id>/                          not tracked
  experiment.json                          title, created, parallel, order of the runs; written last
  lock                                     held by the runner at work, so there is only one
  case/                                    frozen copy of the case
  versions/<id>/version.json, skills/, agent.md     frozen; no skills or agent.md for `none`
  runs/<version>-<n>/outcome.json, prompt.md, log.jsonl, stderr.log, photograph.log, work.txt,
                     out/, work/ (what else the build left), shots/<view>.png, shots/turn/00.png to 35.png
```

JSON files are written to a temporary name, then renamed, so that a reader never sees half a file. Ids (folder and file
names) are letters, digits, `-`, `_` and `.`.

A video in `refs/` (mp4, webm, mov) becomes 24 frames, evenly spaced from its first to its last (all of them if it has
fewer), in `refs/<file>-frames/` when the experiment is made. A build gets the frames, not the video.

## A build

- `claude -p` in an empty folder `%LOCALAPPDATA%\blender-bench\work\<random>\<random>`, moved into the run when it ends.
  The names and content never tell the version or that other runs exist, and `..` holds only the build's own folder.
  The parent goes with it, also after a crash.
- It holds the prompt's references in `refs/` and the skills in `.claude/skills/`. The prompt comes on stdin: the case's
  `prompt.md` and a footer that depends on the case only. The agent prompt is `agent.md` without its frontmatter, given
  with `--append-system-prompt-file`.
- Only the frozen skills: `--setting-sources project` and `--strict-mcp-config` leave out the user's settings, skills and
  MCP servers, and `CLAUDE_CODE_DISABLE_BUNDLED_SKILLS`, `..._AUTO_MEMORY` and `..._CLAUDE_MDS` do the rest. Claude Code
  2.1.355 still lists its built-ins `doctor` and `plugin-authoring` in every version.
- No prompts for permission. Denied: the web, asking the user, and what reaches the owner's other sessions or the
  outside (messages, agent list, schedules, notifications, publishing): `claude.rs`.
- Inherited `CLAUDE*` and `OPENCODE*` variables are removed, except those of the sign-in.
- Claude runs in a Windows job object: all that it starts ends with the build, a stop, or the death of the app.
- The model must write `out/model.blend` and `out/model.glb`: front towards -Y, standing on z = 0, textures packed.
- Nobody answers: a question from the model ends the build.

## How a build ends

The last `result` line of `log.jsonl` says it (`result.rs`).

- No error: `Built` if both files are there and start as their format does, else `Failed`.
- Out of time: `Failed`, and the time counts.
- The model's fault (context or turn limit, refusal, output limit): `Failed`.
- All else, usage limit, network, sign-in, API, an unknown error or no result line: `Waiting` with the reason, and no
  other build starts. A stop by the user also goes back to `Waiting`.

`outside` lists absolute paths in the tool calls that are not in the work folder, Blender's folder, Windows, or a temp
file of the run, after `..` is resolved. It also lists relative paths that climb two folders or more (`../..`), read as
if from the work folder; one folder up is the private parent. It does not see what a script computes, or where a `cd`
went.

## Pictures

They start when no build is left. Yaw 0 looks at the front, 90 at the model's left. One picture width per model, from its
bounding box, for all views and the turntable, so a wrong size does not change the picture; the size is in the checks.
Orthographic, grey surroundings, three suns that turn with the camera, EEVEE, `Standard` view transform. 768 px views,
512 px turntable at pitch 10. A render shows what the file renders, without its cameras and lights; a boolean cutter
drawn as wire or box is left out too.

`photograph.py` exits 3 when the model's files are at fault (the run is `Failed`, with the reason in `shots/broken.txt`).
Any other failure leaves the run `Built`, and the next start tries again.

## Environment

`BENCH_SKILLS_REPO` (default `D:\Project\blender-dev-agents`), `BLENDER_EXE` (default Blender 5.3 in Program Files),
`BENCH_CLAUDE` (a stand-in for `claude.exe`, to try the runner without a model).

    cargo run -p bench --example run -- <case> <repeats> <version>...

## Later

A blind review with a score for each result, and the ranking with quality and time.
