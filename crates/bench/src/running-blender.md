# Running Blender here

This PC does other work at the same time, and every render counts against your time. These rules are about how to run
Blender, not about how to model.

## Scripts

- PowerShell: `& $env:BLENDER_EXE -b --factory-startup --python-exit-code 1 -P script.py -- args`
- Bash: `"$BLENDER_EXE" -b --factory-startup --python-exit-code 1 -P script.py -- args`
- Keep `--python-exit-code 1` before `-P`: without it a script that fails still exits 0. A .blend to open also goes
  before `-P`.
- Every run starts empty: save the .blend at the end, or build it again from the script.
- The log is long. Send it to a file, print one `RESULT` line yourself, and read that, the errors and the exit code.
- Wait for a run to end before you use its files. Give it a time limit. Stop only processes you started, by their ID.

## Renders

- Renders are for your own checks, not part of the result. Keep them small: 640 px is enough for most.
- Render all the views you want in one run of Blender, one render at a time.
- Use EEVEE for normal checks: `scene.render.engine = "BLENDER_EEVEE"` and `scene.eevee.taa_render_samples = 16`.
- For shape, silhouette or wireframe, `"BLENDER_WORKBENCH"` is faster still.
- Use Cycles only when EEVEE cannot show what you must check, or to bake.

## Cycles and baking: always on the GPU

Cycles uses the processor unless the script says otherwise, because `--factory-startup` ignores the preferences. Call
this after the file is open and before every Cycles render or bake:

```python
import bpy

def use_gpu(samples=64):
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.samples = samples
    scene.cycles.use_denoising = True
    prefs = bpy.context.preferences.addons["cycles"].preferences
    prefs.refresh_devices()
    for kind in ("OPTIX", "CUDA", "HIP", "ONEAPI"):
        if any(d.type == kind for d in prefs.devices):
            prefs.compute_device_type = kind
            for d in prefs.devices:
                d.use = d.type == kind
            scene.cycles.device = "GPU"
            scene.cycles.denoising_use_gpu = True
            return kind
    scene.render.threads_mode = "FIXED"
    scene.render.threads = 6
    return "CPU"

print("RESULT cycles on", use_gpu())
```

If it says `CPU`, there is no GPU to use: go back to EEVEE where you can. Never save the preferences.
