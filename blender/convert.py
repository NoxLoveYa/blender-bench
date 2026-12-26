"""Makes a GLB of the model in a .blend that a build at work saved, for the page of a running benchmark.

blender -b --factory-startup --disable-autoexec --offline-mode --python-exit-code 1 -P convert.py -- \
    copy.blend out.glb <folder of the .blend> <work folder>

What a render shows is written as plain meshes, as it stands: nothing is saved but the GLB. Textures that lie in the
work folder are copied next to copy.blend first, and are never held open for longer than that takes. No other file
is opened for a texture, and nothing that is linked from another .blend is exported.
"""
import _winapi
import ctypes
import msvcrt
import os
import re
import sys

import bpy
import numpy as np
from mathutils import Matrix

SOLID = {"MESH", "CURVE", "SURFACE", "META", "FONT"}
SMOOTHEST = 2  # subdivision levels beyond the viewport's: more costs memory that the build needs
LARGEST = 256 << 20  # bytes of one texture that are copied
TOGETHER = 512 << 20  # and of all of one conversion
PIECE = 1 << 20
FLOOR = re.compile(r"floor|ground|backdrop|back_drop|cyclorama|seamless|studio|shadow.?catcher", re.I)
REFERENCE = re.compile(r"(^|[^a-z])(ref|refs|reference|references|blueprint)([^a-z]|$)", re.I)
# A floor or backdrop is this many times wider than the whole model is large; a slab is this thin for its width.
WIDER = 2.5
SLAB = 0.02
# Of Windows, to open a texture.
REPARSE_POINT, SYNCHRONIZE, READ_ATTRIBUTES = 0x400, 0x100000, 0x80
ntdll, kernel32 = ctypes.WinDLL("ntdll"), ctypes.WinDLL("kernel32")


def renderable(layer):
    """The objects of the collections that are shown and rendered."""
    if layer.exclude or layer.hide_viewport or layer.collection.hide_viewport or layer.collection.hide_render:
        return
    yield from layer.collection.objects
    for child in layer.children:
        yield from renderable(child)


def cutters(objects):
    """Boolean operands shown as wire or box: helpers that the modeller forgot to hide."""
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
    """The objects of the model, with the file set to evaluate them as a render does."""
    scene, layer = bpy.context.scene, bpy.context.view_layer
    active = layer.objects.active
    if active and active.mode != "OBJECT":
        bpy.ops.object.mode_set(mode="OBJECT")
    shown = {
        o
        for o in renderable(layer.layer_collection)
        if not (o.hide_render or o.hide_viewport or o.hide_get(view_layer=layer) or o.is_shadow_catcher)
        and o.visible_camera
    }
    shown -= cutters(scene.objects)
    for obj in bpy.data.objects:
        obj.show_instancer_for_viewport = obj.show_instancer_for_render
        for modifier in obj.modifiers:
            modifier.show_viewport = modifier.show_render
            if modifier.type in {"SUBSURF", "MULTIRES"}:
                modifier.levels = max(modifier.levels, min(modifier.render_levels, SMOOTHEST))
    scene.frame_set(scene.frame_current)
    return shown


def gather(shown):
    """(object, mesh, matrix) of every piece that shows, instances included; alike ones share their mesh."""
    meshes, parts = {}, []
    depsgraph = bpy.context.evaluated_depsgraph_get()
    for instance in depsgraph.object_instances:
        obj = instance.object
        source = (instance.parent if instance.is_instance else obj).original
        if obj.type not in SOLID or source not in shown:
            continue
        if not instance.is_instance and not instance.show_self:
            continue
        if instance.is_instance and source.instance_type == "COLLECTION" and obj.original.hide_render:
            continue
        materials = [slot.material.original if slot.material else None for slot in obj.material_slots]
        own = 0 if obj.type == "MESH" else obj.original.as_pointer()
        key = (obj.data.as_pointer(), own, tuple(m.as_pointer() if m else 0 for m in materials))
        matrix = instance.matrix_world.copy()
        if key not in meshes:
            # Of an instance, as geometry nodes make them, only its data tells the shape: `new_from_object`
            # gives an empty one.
            if instance.is_instance and obj.type == "MESH":
                mesh = obj.data.copy()
            else:
                mesh = bpy.data.meshes.new_from_object(obj, preserve_all_data_layers=True, depsgraph=depsgraph)
            for i, material in enumerate(mesh.materials):
                slot = materials[i] if i < len(materials) else None
                mesh.materials[i] = slot or (material.original if material else None)
            meshes[key] = mesh
        if meshes[key].polygons:
            parts.append((source, meshes[key], matrix))
    return parts


def upstream(socket):
    """The nodes that feed this input, the nearest first, those of groups too."""
    waiting, seen = [link.from_node for link in socket.links], set()
    while waiting:
        node = waiting.pop(0)
        if node in seen:
            continue
        seen.add(node)
        yield node
        if node.type == "GROUP" and node.node_tree:
            waiting += [n for n in node.node_tree.nodes if n.type in {"TEX_IMAGE", "RGB", "VALTORGB"}]
        waiting += [link.from_node for i in node.inputs for link in i.links]


def whereabouts(image, beside):
    path = image.filepath
    if path.startswith("//"):
        path = os.path.join(beside, path[2:])
    return os.path.normpath(path)


class Name(ctypes.Structure):
    """`UNICODE_STRING`"""

    _fields_ = [("length", ctypes.c_ushort), ("room", ctypes.c_ushort), ("text", ctypes.c_wchar_p)]


class Object(ctypes.Structure):
    """`OBJECT_ATTRIBUTES`"""

    _fields_ = [
        ("length", ctypes.c_ulong),
        ("root", ctypes.c_void_p),
        ("name", ctypes.POINTER(Name)),
        ("attributes", ctypes.c_ulong),
        ("security", ctypes.c_void_p),
        ("quality", ctypes.c_void_p),
    ]


def open_part(folder, name, last):
    """The handle of what has this name in the open folder, a link as itself: nothing is followed. Only the last part,
    the file, is opened to be read."""
    size = len(name.encode("utf-16-le", "surrogatepass"))
    text = Name(size, size, name)
    what = Object(ctypes.sizeof(Object), folder, ctypes.pointer(text), 0x40, None, None)  # any case of letters
    handle, status = ctypes.c_void_p(), (ctypes.c_void_p * 2)()
    access = SYNCHRONIZE | (0x80000000 if last else READ_ATTRIBUTES)
    # A file or a folder, waited for, the link itself, also a folder that only a backup may open.
    options = (0x40 if last else 0x1) | 0x20 | 0x00200000 | 0x4000
    result = ntdll.NtCreateFile(
        ctypes.byref(handle), ctypes.c_ulong(access), ctypes.byref(what), status, None, 0, 7, 1, options, None, 0
    )
    if result < 0:
        raise OSError(f"{name} cannot be opened: {result & 0xFFFFFFFF:#x}")
    return handle.value


def is_link(handle):
    found = (ctypes.c_ulong * 2)()
    if not kernel32.GetFileInformationByHandleEx(ctypes.c_void_p(handle), 9, found, ctypes.sizeof(found)):
        raise ctypes.WinError()
    return bool(found[0] & REPARSE_POINT)


def final_name(handle):
    """Where what is open really is, with each name as it is written there."""
    name = ctypes.create_unicode_buffer(1 << 15)
    if not kernel32.GetFinalPathNameByHandleW(ctypes.c_void_p(handle), name, len(name), 0):
        raise ctypes.WinError()
    return name.value


def of_work(work):
    """The folder above the work root, the names from there to the work folder, and how its path may be written: as it
    was given, or with the links above the work root resolved. The work root, the work folder and its parent are taken
    by their names: none of them may be a link."""
    work = os.path.normpath(work)
    above, names = work, []
    for _ in range(3):
        above, name = os.path.split(above)
        names.insert(0, name)
    return above, names, (work, os.path.join(os.path.realpath(above), *names))


def parts_below(path, folders):
    """The names that lead from the work folder to `path`, by the text alone; None if it is not below it."""
    parts = os.path.normpath(path).split("\\")
    for folder in folders:
        start = folder.split("\\")
        rest = parts[len(start) :]
        if rest and [os.path.normcase(p) for p in parts[: len(start)]] == [os.path.normcase(p) for p in start]:
            # Not a stream of a file, and no name that is longer than one can be.
            return None if any(not p or ":" in p or p in {".", ".."} or len(p) > 255 for p in rest) else rest


def open_within(path, work):
    """A file of the build, open in a way that lets it be written, renamed and deleted meanwhile, or None. A path that
    is not below the work folder by its text is not opened at all. Below it each part is opened from the one before it,
    so that no link is followed, also one that takes a part's place meanwhile."""
    above, names, folders = work
    parts = parts_below(path, folders)
    if not parts:
        return None
    handle = _winapi.CreateFile(above, READ_ATTRIBUTES, 7, 0, _winapi.OPEN_EXISTING, 0x02000000, 0)
    try:
        own = ""
        for number, name in enumerate(names + parts):
            inside = open_part(handle, name, number == len(names) + len(parts) - 1)
            _winapi.CloseHandle(handle)
            handle = inside
            if is_link(handle):
                return None
            if number == len(names) - 1:
                own = final_name(handle)
        # A folder on the way may have been moved away since it was opened. Folders of one name in other case are two.
        if not final_name(handle).startswith(own + "\\"):
            return None
        file = open(msvcrt.open_osfhandle(handle, os.O_RDONLY), "rb")
        handle = None
        return file
    finally:
        if handle:
            _winapi.CloseHandle(handle)


def copy_texture(path, to, work, most):
    """Copies a texture that lies in the work folder, `most` bytes at most. Gives how many it read, and whether `to`
    holds all of it."""
    read = 0
    try:
        file = open_within(path, work)
        if not file:
            return read, False
        with file, open(to, "wb") as copy:
            if os.fstat(file.fileno()).st_size > most:
                return read, False
            while part := file.read(PIECE):
                read += len(part)
                if read > most:
                    return read, False  # it grew
                copy.write(part)
        return read, True
    except OSError:
        return read, False  # it is not there: the material shows without it


def bring(images, beside, work, room):
    """Copies the textures that lie in the work folder and points their images at the copies. Every other image loses its
    path, so that neither Blender nor the exporter opens a file for it. Gives the images of reference pictures."""
    inside, left = of_work(work), TOGETHER
    refs = os.path.normcase(os.path.join(work, "refs", ""))
    references = set()
    for number, image in enumerate(images):
        if not image.filepath:
            continue
        # Told by where it is, before it is pointed elsewhere.
        path = whereabouts(image, beside)
        if os.path.normcase(path).startswith(refs):
            references.add(image)
        image.filepath_raw = ""
        if image.packed_file or image.source not in {"FILE", "TILED"}:
            continue
        if image.source == "TILED":
            path = path.replace("<UDIM>", "1001")
        copy = os.path.join(room, f"{number}{os.path.splitext(path)[1]}")
        read, whole = copy_texture(path, copy, inside, min(LARGEST, left))
        left -= read
        if whole:
            image.filepath_raw = copy
            image.source = "FILE"
    return references


def is_usable(image):
    if image.packed_file:
        return True
    path = bpy.path.abspath(image.filepath, library=image.library)
    return image.source == "FILE" and os.path.isfile(path) and os.path.getsize(path) > 0


def is_readable(socket):
    """Whether the glTF exporter can tell what feeds this input."""
    node = socket.links[0].from_node
    if node.type in {"TEX_IMAGE", "VERTEX_COLOR"}:
        return node.type == "VERTEX_COLOR" or node.image is not None
    passes = node.type in {"MATH", "SEPARATE_COLOR", "NORMAL_MAP"}
    passes = passes or node.type == "MIX" and node.blend_type == "MULTIPLY"
    linked = [i for i in node.inputs if i.is_linked]
    return passes and bool(linked) and all(is_readable(i) for i in linked)


def colours(socket, depth=0):
    """The plain colours that go into this input."""
    if not socket.is_linked:
        return [socket.default_value[:3]] if socket.type == "RGBA" else []
    node = socket.links[0].from_node
    if depth > 16 or node.type == "BSDF_TRANSPARENT":
        return []
    if node.type == "RGB":
        return [node.outputs[0].default_value[:3]]
    if node.type == "VALTORGB":
        return [stop.color[:3] for stop in node.color_ramp.elements]
    if node.type == "REROUTE":
        return colours(node.inputs[0], depth + 1)
    inputs = [i for i in node.inputs if i.enabled and i.type in {"RGBA", "SHADER"}]
    return [c for i in inputs for c in colours(i, depth + 1)]


def feed(tree, target, origin, material):
    """Gives `target` what comes nearest to the look of what feeds `origin`: a texture, vertex colours or a colour."""
    nodes = list(upstream(origin))
    images = [n for n in nodes if n.type == "TEX_IMAGE" and n.image and n.image.colorspace_settings.name == "sRGB"]
    found = images or [n for n in nodes if n.type == "VERTEX_COLOR"]
    if found and found[0].id_data == tree:
        tree.links.new(found[0].outputs["Color"], target)
        return
    plain = colours(origin)
    colour = np.mean(plain, axis=0) if plain else material.diffuse_color[:3]
    for link in list(target.links):
        tree.links.remove(link)
    target.default_value = (*colour, 1)


def simplify(material):
    """Rewires what the glTF exporter cannot read, which it would show white or black. Nothing is baked."""
    tree = material.node_tree
    output = tree and (tree.get_output_node("EEVEE") or tree.get_output_node("ALL"))
    if not output or not output.inputs["Surface"].is_linked:
        return
    for node in tree.nodes:
        if node.type == "TEX_IMAGE" and node.image and not is_usable(node.image):
            node.image = None
    surface = output.inputs["Surface"]
    shader = surface.links[0].from_node
    if shader.type != "BSDF_PRINCIPLED":
        shader = next((n for n in upstream(surface) if n.type == "BSDF_PRINCIPLED" and n.id_data == tree), None)
        if not shader:
            shader = tree.nodes.new("ShaderNodeBsdfPrincipled")
            shader.inputs["Roughness"].default_value = 0.7
            feed(tree, shader.inputs["Base Color"], surface, material)
        tree.links.new(shader.outputs[0], surface)
    base = shader.inputs["Base Color"]
    if base.is_linked and not is_readable(base):
        feed(tree, base, base, material)
    for name, value in (("Metallic", 0), ("Roughness", 0.5), ("Alpha", 1), ("Emission Color", (0, 0, 0, 1))):
        socket = shader.inputs[name]
        if socket.is_linked and not is_readable(socket):
            tree.links.remove(socket.links[0])
            socket.default_value = value


def corners(mesh, cache):
    if mesh not in cache:
        points = np.empty(len(mesh.vertices) * 3, dtype=np.float32)
        mesh.vertices.foreach_get("co", points)
        cache[mesh] = points.reshape(-1, 3)
    return cache[mesh]


def is_sheet(points):
    size = np.ptp(points, axis=0)
    return size.min() <= 1e-4 * size.max()


def of_model(parts, references):
    """Without reference pictures, floors and backdrops. A part is taken for one only when the rest is far smaller."""
    cache, kept, boxes = {}, [], []
    for source, mesh, matrix in parts:
        points = corners(mesh, cache)
        shows = {n.image for m in mesh.materials if m and m.node_tree for n in m.node_tree.nodes if n.type == "TEX_IMAGE"}
        if is_sheet(points) and (REFERENCE.search(source.name) or shows & references):
            continue
        world = points @ np.array(matrix)[:3, :3].T + np.array(matrix)[:3, 3]
        kept.append((source, mesh, matrix))
        boxes.append((world.min(axis=0), world.max(axis=0)))

    def is_named(i):
        return FLOOR.search(kept[i][0].name) or FLOOR.search(kept[i][1].name)

    def is_slab(i):
        width = boxes[i][1] - boxes[i][0]
        return width[2] <= SLAB * min(width[0], width[1])

    suspects = {i for i in range(len(kept)) if is_named(i) or is_slab(i)}
    rest = [box for i, box in enumerate(boxes) if i not in suspects]
    if not rest:
        return kept
    low = np.min([box[0] for box in rest], axis=0)
    size = float((np.max([box[1] for box in rest], axis=0) - low).max())

    def is_floor(i):
        width = boxes[i][1] - boxes[i][0]
        if is_named(i) and max(width[0], width[1]) >= WIDER * size:
            return True
        # Unnamed: also wide both ways, and all of the model stands on it.
        return is_slab(i) and min(width[0], width[1]) >= WIDER * size and boxes[i][1][2] <= low[2] + 0.02 * size

    return [part for i, part in enumerate(kept) if i not in suspects or not is_floor(i)]


def export(parts, path):
    scene = bpy.data.scenes.new("model")
    for source, mesh, matrix in parts:
        # Flat by a scale of 0 is a part like any other; a line or a point by it is not there.
        if sum(abs(x) > 0 for x in matrix.to_scale()) < 2:
            continue
        turned = matrix.determinant()
        plain = Matrix.LocRotScale(*matrix.decompose())
        # A shear, a mirror or a scale of 0 does not fit into place, turn and scale: it goes into the mesh.
        fits = turned > 0 and all(abs(x) < 1e-4 for row in (plain - matrix) for x in row)
        if not fits:
            mesh = mesh.copy()
            mesh.transform(matrix)
            if turned < 0:
                mesh.flip_normals()
        obj = bpy.data.objects.new(source.name, mesh)
        if fits:
            obj.matrix_world = matrix
        scene.collection.objects.link(obj)
    if not scene.collection.objects:
        sys.exit("there is nothing to show")
    bpy.context.window.scene = scene
    bpy.ops.export_scene.gltf(
        filepath=path,
        export_format="GLB",
        use_active_scene=True,
        export_animations=False,
        export_skins=False,
        export_morph=False,
    )


def main():
    blend, glb, beside, work = sys.argv[sys.argv.index("--") + 1 :]
    bpy.ops.wm.open_mainfile(filepath=blend, load_ui=False)
    # What is linked from other files could be anything of this PC: it goes, with all that came with it.
    bpy.data.batch_remove(bpy.data.libraries)
    # Before anything is evaluated, which may read a texture.
    references = bring(bpy.data.images, beside, work, os.path.dirname(blend))
    parts = of_model(gather(stage()), references)
    for material in {m for _, mesh, _ in parts for m in mesh.materials if m}:
        simplify(material)
    export(parts, glb)


if __name__ == "__main__":
    main()
