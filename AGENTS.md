# For agents that change this repo

To *run* benchmarks, read `docs/AGENT-GUIDE.md` instead. How it works: `docs/ARCHITECTURE.md`.

## Layout

- `crates/bench`: the store, the runner and the background process. No UI.
- `crates/cli`: `bbench`, the command line for agents.
- `app`: the window.
- `blender/photograph.py`: checks and renders one result. `cases/`, `versions/`: data, tracked.
- `tools/build.ps1`: release build into `E:\tools\blender-bench` (or `-To <folder>`), which agents use.
- `tools/package.ps1`: the zip of a release. Release: version in `Cargo.toml`, `CHANGELOG.md`, tag `v<version>`, zip.

## Checks

```powershell
cargo fmt --check
cargo clippy -p bench -p bbench --all-targets -- -D warnings
cargo test -p bench -p bbench
```

Windows only: through `mq`, use `-Class test` for clippy too. For `app`, add `-p blender-bench`. One test of `bbench`: `cargo test -p bbench --test cli <part of its name>`.

## Never a real model run

A build spends the owner's Claude allowance or ChatGPT plan: start one only on the owner's word. To try the runner or `bbench`, set
`BENCH_CLAUDE` to a program that stands for `claude.exe`: it reads the prompt on stdin, writes `out/model.blend` and
`out/model.glb` in its folder and prints a `result` line (see `crates/cli/tests/cli/main.rs`, which stands in for Claude
and Blender itself). `BENCH_CODEX` stands for `codex.exe` the same way (arguments from `exec`, JSON lines out). With
stand-ins, also set `BLENDER_BENCH_ROOT` to a scratch store and `BENCH_STATE_DIR` to a
scratch folder, so that the owner's benchmarks and limit stay as they are.

- A benchmark's background process is not your child: it goes on when your command ends. `bbench stop <id>` ends it.
- `bbench open` opens a window on the owner's screen.
- When `docs/AGENT-GUIDE.md` changes, `bbench` must be built again: `guide` holds it.
