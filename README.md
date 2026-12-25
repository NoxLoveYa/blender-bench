# blender-bench

Which model, and which version of the Blender skills, makes the best model from the same prompt and pictures?

It runs up to five builds of each version and shows them side by side with their time and cost. A model that you
choose can then score them blind, and the versions are ranked by quality and speed. You can grade the results yourself,
blind or not: look at each one in 3D from any side, give it 1 to 10, and write down what is better and worse. Windows
only. It needs Blender 5.3, a graphics card with DirectX 12 for the 3D (without one, pictures show), `ffmpeg` for
video references, and the program of the models you use: Claude Code, signed in, for Claude models; Codex CLI
(0.180.0), signed in with ChatGPT, for GPT models.

Builds run on your Claude or ChatGPT account with full access to a shell, without asking.

## Install

Download the zip of the [latest release](https://github.com/NoxLoveYa/blender-bench/releases/latest), unpack it into a
folder of your own and start `blender-bench.exe`. Keep its folders together: `cases` and `versions` are read there, and
the results go to `experiments` beside them. The programs are not signed, so Windows may warn at the first start.

The versions "skills of 4b14dec" need a clone of [blender-dev-agents](https://github.com/NoxLoveYa/blender-dev-agents);
choose its folder under Settings, "Skills repo". Those without skills need nothing more.

From source, with Rust 1.95:

    cargo run -p blender-bench

`cargo run -p blender-bench -- --demo` shows the window with invented data and never starts a build.

A second start brings the window to the front. `blender-bench --window [--benchmark <id>] [--screen
compare|runs|ranking|rank]` opens another, independent one, as many as wanted; so does Ctrl+N.

Each benchmark runs in a background process of its own, so it goes on when the window or the command that started it
ends. At most 4 jobs run on the PC at once.

AI agents use `bbench`, which does the same without a window. `powershell -ExecutionPolicy Bypass -File
tools\build.ps1 -To <folder>` puts both programs there (default `E:\tools\blender-bench`). Guide: `docs/AGENT-GUIDE.md`; a skill to give agents: `skill/blender-bench/`.

How it works: `docs/ARCHITECTURE.md`.

Licence: Apache-2.0 (`LICENSE`). The kettle reference pictures are CC0: `cases/kettle/SOURCE.md`.

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)
