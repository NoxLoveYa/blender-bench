# Source of the reference pictures

Builds do not get this file: `crates/bench/src/runner/build.rs` copies only `refs/` into a build's folder, and the
prompt is made from `prompt.md` and a footer.

- Asset: "Vintage Electric Kettle", id `vintage_electric_kettle`, from Poly Haven
  (https://polyhaven.com/a/vintage_electric_kettle).
- Author: SV Garip.
- Licence: CC0 (https://polyhaven.com/license). No attribution needed; recorded here anyway.
- Downloaded: 2026-12-24, the 2k .blend and its textures (file list: https://api.polyhaven.com/files/vintage_electric_kettle).
  The model is not in this repository.

## How `refs/` was made

- A copy of the source, with geometry, textures and shading unchanged: object and materials renamed, textures packed,
  saved as `model.blend`. It already faced -Y with the dial in front and stood on z = 0 (0.321 x 0.249 x 0.305 m,
  14 838 triangles).
- The six views: `blender/photograph.py` on that copy and `case.json`.
- The close-ups: the stage, lights and camera of `photograph.py`, with a narrower picture:

| file | yaw | pitch | centre (x, y, z) | picture width, m |
|---|---|---|---|---|
| close-dial | 0 | 0 | 0, -0.09, 0.1315 | 0.085 |
| close-handle | 55 | 15 | 0.035, 0, 0.228 | 0.19 |
| close-plugs | 55 | 25 | 0.135, 0, 0.022 | 0.135 |
| close-spout | 330 | 30 | -0.143, 0, 0.188 | 0.085 |

- The PNG text chunks were removed from every picture: Blender writes the path of the .blend into them.
