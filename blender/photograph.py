"""Checks one result and renders it from the case's angles, the same way for all.

blender -b --factory-startup --disable-autoexec --python-exit-code 1 -P photograph.py -- \
    model.blend model.glb shots case.json

Writes shots/<view>.png, shots/turn/00.png to 35.png and shots/checks.json.
Exit 3: the model's files are at fault, and the reason is in shots/broken.txt.
"""
import json
import math
import os
import sys

import bmesh
import bpy
import numpy as np

BROKEN = 3
VIEW_PIXELS = 768
TURN_PIXELS = 512
TURN_FRAMES = 36
TURN_PITCH = 10.0
MARGIN = 1.08
GREY = 0.2  # linear: a middle grey on screen; also the soft light from all around
# name, degrees from the camera around the model, degrees above the horizon, strength, shadows
LIGHTS = (("key", -35, 40, 2.0, True), ("fill", 55, 10, 0.7, False), ("rim", 150, 35, 1.5, True))
GEOMETRY = {"MESH", "CURVE", "SURFACE", "META", "FONT", "CURVES", "POINTCLOUD", "VOLUME"}
NO_MESH = {"CURVES", "POINTCLOUD", "VOLUME"}


class Broken(Exception):
    pass


def open_blend(path):
    try:
        bpy.ops.wm.open_mainfile(filepath=path, load_ui=False)
    except RuntimeError as error:
        raise Broken(f"out/model.blend does not open: {error}".strip())


def renderable(layer):
    """The objects of the collections that a render shows."""
    if layer.exclude or layer.collection.hide_render:
        return
    yield from layer.collection.objects
    for child in layer.children:
        yield from renderable(child)


def cutters(objects):
    """Boolean operands shown as wire or box: helpers that the modeller forgot to hide from the render."""
    found = set()
    for obj in objects:
        for modifier in obj.modifiers:
            if modifier.type == "BOOLEAN":
                if modifier.operand_type == "OBJECT" and modifier.object:
                    found.add(modifier.object)
                elif modifier.operand_type == "COLLECTION" and modifier.collection:
                    found.update(modifier.collection.all_objects)
    return {o for o in found if o.display_type in {"WIRE", "BOUNDS"}}


def stage():
    """A scene of our own with the model in it: no settings, world, cameras or lights of the file."""
    source = bpy.context.scene
    shown = {o for o in renderable(bpy.context.view_layer.layer_collection) if not o.hide_render and o.visible_camera}
    shown -= cutters(source.objects)
    dropped = {o for o in bpy.data.objects if o.type in {"CAMERA", "LIGHT", "LIGHT_PROBE"}}
    shown -= dropped
    # A list, because hiding and linking below rebuild `all_objects`: a loop over it skips objects or gives None.
    kept = [o for o in source.collection.all_objects if o not in dropped]
    for obj in dropped:
        bpy.data.objects.remove(obj)
    scene = bpy.data.scenes.new("photograph")
    for obj in kept:
        scene.collection.objects.link(obj)
        obj.hide_render = obj.hide_viewport = obj not in shown
    # What is counted is what is rendered.
    for obj in bpy.data.objects:
        obj.show_instancer_for_viewport = obj.show_instancer_for_render
        for modifier in obj.modifiers:
            modifier.show_viewport = modifier.show_render
            if modifier.type in {"SUBSURF", "MULTIRES"}:
                modifier.levels = modifier.render_levels
    scene.frame_set(source.frame_current)
    bpy.context.window.scene = scene
    return scene, shown


def images(tree, seen):
    for node in tree.nodes:
        if node.type in {"TEX_IMAGE", "TEX_ENVIRONMENT"} and node.image:
            yield node.image
        elif node.type == "GROUP" and node.node_tree and node.node_tree not in seen:
            seen.add(node.node_tree)
            yield from images(node.node_tree, seen)


def measure(shown):
    """The counts and the bounding box, of the evaluated meshes with all their instances."""
    low = np.full(3, np.inf)
    high = np.full(3, -np.inf)
    triangles = open_edges = 0
    objects, materials = set(), set()
    for instance in bpy.context.evaluated_depsgraph_get().object_instances:
        obj = instance.object
        source = instance.parent if instance.is_instance else obj
        if obj.type not in GEOMETRY or source.original not in shown:
            continue
        if not instance.is_instance and not instance.show_self:
            continue
        matrix = np.array(instance.matrix_world)
        if obj.type in NO_MESH:
            points = np.array(obj.bound_box, dtype=np.float64)
            slots = [slot.material for slot in obj.material_slots]
        else:
            mesh = obj.to_mesh()
            points = np.empty(len(mesh.vertices) * 3, dtype=np.float32)
            mesh.vertices.foreach_get("co", points)
            points = points.reshape(-1, 3)
            mesh.calc_loop_triangles()
            triangles += len(mesh.loop_triangles)
            edges = bmesh.new()
            edges.from_mesh(mesh)
            open_edges += sum(not edge.is_manifold for edge in edges.edges)
            edges.free()
            slots = [slot.material for slot in obj.material_slots] or list(mesh.materials)
            obj.to_mesh_clear()
        if not len(points):
            continue
        world = points @ matrix[:3, :3].T + matrix[:3, 3]
        low = np.minimum(low, world.min(axis=0))
        high = np.maximum(high, world.max(axis=0))
        objects.add(obj.original.name)
        materials.update(m.original for m in slots if m)
    if not objects or not np.isfinite([low, high]).all() or not (high - low).max() > 0:
        raise Broken("out/model.blend has nothing to render")
    textures = {image for m in materials if m.node_tree for image in images(m.node_tree, set())}
    checks = {
        "triangles": triangles,
        "objects": len(objects),
        "materials": len(materials),
        "textures": len(textures),
        "non_manifold_edges": open_edges,
        "size": [round(float(v), 4) for v in high - low],
    }
    return checks, (low + high) / 2, high - low


def setup(scene):
    render = scene.render
    render.engine = "BLENDER_EEVEE"
    render.resolution_percentage = 100
    render.pixel_aspect_x = render.pixel_aspect_y = 1
    render.film_transparent = False
    render.use_border = render.use_compositing = render.use_sequencer = render.use_freestyle = False
    render.image_settings.file_format = "PNG"
    render.image_settings.color_mode = "RGB"
    scene.eevee.taa_render_samples = 32
    # As painted: no filmic curve over the colours.
    scene.display_settings.display_device = "sRGB"
    scene.view_settings.view_transform = "Standard"
    scene.view_settings.look = "None"
    scene.view_settings.exposure = 0
    scene.view_settings.gamma = 1

    world = bpy.data.worlds.new("photograph")
    background = world.node_tree.nodes["Background"]
    background.inputs["Color"].default_value = (GREY, GREY, GREY, 1)
    background.inputs["Strength"].default_value = 1
    scene.world = world

    lights = []
    for name, around, above, strength, shadows in LIGHTS:
        data = bpy.data.lights.new(name, "SUN")
        data.energy = strength
        data.angle = math.radians(25)
        data.use_shadow = shadows
        light = bpy.data.objects.new(name, data)
        scene.collection.objects.link(light)
        lights.append((light, around, above))
    camera = bpy.data.cameras.new("photograph")
    camera.type = "ORTHO"
    camera = bpy.data.objects.new("photograph", camera)
    scene.collection.objects.link(camera)
    scene.camera = camera
    return camera, lights


def towards(yaw, pitch):
    """The turn of a camera or sun that looks from this angle: 0 is the front (-Y), 90 the model's left (+X)."""
    return (math.radians(90 - pitch), 0, math.radians(yaw))


def framing(size, pitches):
    """One picture width for all angles of a model, so that it does not zoom as it turns."""
    across = math.hypot(size[0], size[1])
    up = max(size[2] * abs(math.cos(p)) + across * abs(math.sin(p)) for p in map(math.radians, pitches))
    return MARGIN * max(across, up)


def shoot(scene, camera, lights, center, radius, yaw, pitch, pixels, path):
    y, p = math.radians(yaw), math.radians(pitch)
    away = np.array((math.sin(y) * math.cos(p), -math.cos(y) * math.cos(p), math.sin(p)))
    camera.location = tuple(center + away * radius * 4)
    camera.rotation_euler = towards(yaw, pitch)
    camera.data.clip_start = radius * 0.01
    camera.data.clip_end = radius * 20
    for light, around, above in lights:
        light.rotation_euler = towards(yaw + around, above)
    scene.render.resolution_x = scene.render.resolution_y = pixels
    scene.render.filepath = path
    bpy.ops.render.render(write_still=True, scene=scene.name)


def check_glb(path):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    try:
        bpy.ops.import_scene.gltf(filepath=path)
    except Exception as error:  # the importer raises many kinds on a bad file
        raise Broken(f"out/model.glb does not import: {error}".strip()[:300])
    if not any(o.type == "MESH" and o.data.polygons for o in bpy.data.objects):
        raise Broken("out/model.glb holds no mesh")


def photograph(blend, glb, shots, case):
    with open(case, encoding="utf-8") as file:
        views = json.load(file)["views"]
    for view in views:
        # Not `Broken`: a bad name is the fault of the case, not of the model.
        if os.path.basename(view["name"]) != view["name"]:
            raise ValueError(f"the view name {view['name']!r} leads out of the shots folder")
    open_blend(blend)
    scene, shown = stage()
    checks, center, size = measure(shown)
    camera, lights = setup(scene)
    camera.data.ortho_scale = framing(size, [v["pitch"] for v in views] + [TURN_PITCH])
    radius = float(np.linalg.norm(size)) / 2
    os.makedirs(os.path.join(shots, "turn"), exist_ok=True)
    for view in views:
        path = os.path.join(shots, view["name"] + ".png")
        shoot(scene, camera, lights, center, radius, view["yaw"], view["pitch"], VIEW_PIXELS, path)
    for i in range(TURN_FRAMES):
        path = os.path.join(shots, "turn", f"{i:02d}.png")
        shoot(scene, camera, lights, center, radius, i * 360 / TURN_FRAMES, TURN_PITCH, TURN_PIXELS, path)
    check_glb(glb)
    with open(os.path.join(shots, "checks.json"), "w", encoding="utf-8") as file:
        json.dump(checks, file, indent=2)


def main():
    blend, glb, shots, case = sys.argv[sys.argv.index("--") + 1:]
    try:
        photograph(blend, glb, shots, case)
    except Broken as reason:
        os.makedirs(shots, exist_ok=True)
        with open(os.path.join(shots, "broken.txt"), "w", encoding="utf-8") as file:
            file.write(str(reason))
        print(reason)
        sys.exit(BROKEN)


main()
