# blender-bench

Which model, and which version of the Blender skills, makes the best model from the same prompt and pictures?

It runs up to five builds of each version and shows them side by side with their time and cost. Windows only. It needs Rust
1.95, Blender 5.3, `ffmpeg` for video references, and Claude Code signed in.

Builds run on your account with full access to a shell, without asking.

    cargo run -p blender-bench

`cargo run -p blender-bench -- --demo` shows the window with invented data and never starts a build.

How it works: `docs/ARCHITECTURE.md`.