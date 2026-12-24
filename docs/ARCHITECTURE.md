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
  experiment.json                          title, created, parallel, order of the runs
  case/                                    frozen copy of the case
  versions/<id>/version.json, skills/, agent.md     frozen; no skills or agent.md for `none`
  runs/<version>-<n>/outcome.json, log.jsonl, out/, shots/<view>.png, shots/turn/00.png to 35.png
```

JSON files are written to a temporary name, then renamed, so that a reader never sees half a file.

## A build

- `claude -p` in an empty folder with a random name under `%LOCALAPPDATA%\blender-bench\work`, moved into the run when it
  ends. The folder's name and content never tell the version or that other runs exist.
- It holds the prompt's references in `refs/` and the skills in `.claude/skills/`. The agent prompt is `agent.md` without
  its frontmatter. Settings of the user, MCP servers and the web are off.
- The model must write `out/model.blend` and `out/model.glb`: front towards -Y, standing on z = 0, textures packed.
- Nobody answers: a question from the model ends the build.
- A stop by a usage limit, the network or the app is not the model's fault: the run goes back to `Waiting`.

## Pictures

They start when no build is left. Yaw 0 looks at the front, 90 at the model's left. The model is scaled to its bounding
box, so a wrong size does not change the picture; the size is in the checks.

## Later

A blind review with a score for each result, and the ranking with quality and time.