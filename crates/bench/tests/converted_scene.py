"""The `.blend` of the test with the real Blender: what a conversion must keep and what it must leave out.

blender -b --factory-startup -P converted_scene.py -- <work folder> <file that no script of the .blend may make>
"""
import _winapi
import math
import os
import sys

import bpy

work, marker = sys.argv[sys.argv.index("--") + 1 :]
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene


def add(name, kind="cube", at=(0, 0, 0), size=(1, 1, 1), material=None):
    if kind == "cube":
        bpy.ops.mesh.primitive_cube_add(size=1, location=at)
    elif kind == "plane":
        bpy.ops.mesh.primitive_plane_add(size=1, location=at)
    else:
        bpy.ops.mesh.primitive_uv_sphere_add(radius=0.5, location=at)
    obj = bpy.context.object
    obj.name = obj.data.name = name
    obj.scale = size
    if material:
        obj.data.materials.append(material)
    return obj


def material(name):
    made = bpy.data.materials.new(name)
    made.use_nodes = True
    return made, made.node_tree, made.node_tree.nodes["Principled BSDF"]


image = bpy.data.images.new("skin", 4, 4)
image.pixels = [0.2, 0.6, 0.3, 1.0] * 16
image.filepath_raw = work + "/out/textures/skin.png"
image.file_format = "PNG"
image.save()
skin, tree, shader = material("skin")
texture = tree.nodes.new("ShaderNodeTexImage")
texture.image = image
tree.links.new(texture.outputs["Color"], shader.inputs["Base Color"])

# Only nodes: the colour must come from the ramp.
red, tree, shader = material("red")
noise = tree.nodes.new("ShaderNodeTexNoise")
ramp = tree.nodes.new("ShaderNodeValToRGB")
for stop in ramp.color_ramp.elements:
    stop.color = (0.8, 0.0, 0.0, 1.0)
tree.links.new(noise.outputs["Fac"], ramp.inputs["Fac"])
tree.links.new(ramp.outputs["Color"], shader.inputs["Base Color"])

add("Body", at=(0, 0, 0.9), size=(0.8, 0.5, 1.6), material=skin)
buttons = add("Buttons", at=(0, -0.3, 0.6), size=(0.1, 0.1, 0.1), material=red)
array = buttons.modifiers.new("array", "ARRAY")
array.count = 3
array.relative_offset_displace = (0, 0, 2)
twin = buttons.copy()
twin.name = "Twin"
twin.location.y = 0.3
scene.collection.objects.link(twin)

head = add("Head", "sphere", at=(0, 0, 2.0), size=(0.5, 0.5, 0.5))
head.shape_key_add(name="Basis")
tall = head.shape_key_add(name="tall")
for point in tall.data:
    point.co.z *= 2
tall.value = 1.0

# Flat, and parts of the model all the same.
add("Tray", at=(0, 0, 1.72), size=(1.5, 1.5, 0.005))
add("Stand", at=(0, 0, 0.05), size=(1.4, 1.4, 0.01))
# Flattened by a scale of 0, as a modeller may do.
add("Badge", at=(0, -0.3, 1.2), size=(0.1, 0.0, 0.1))
# What is no part of it.
add("Floor", "plane", size=(20, 20, 1))
add("Backdrop", at=(0, 6, 4), size=(20, 0.1, 8))
add("ref_front", "plane", at=(2, 0, 1)).rotation_euler.x = math.pi / 2
add("Hidden", at=(3, 0, 0)).hide_set(True)
add("NotRendered", at=(3, 0, 1)).hide_render = True
reference = bpy.data.objects.new("Reference", None)
reference.empty_display_type = "IMAGE"
reference.data = image
scene.collection.objects.link(reference)
scene.collection.objects.link(bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera")))
scene.collection.objects.link(bpy.data.objects.new("Light", bpy.data.lights.new("Light", "SUN")))

cutter = add("Cutter", at=(0.4, 0, 0.9), size=(0.2, 0.2, 0.2))
cutter.display_type = "WIRE"
boolean = bpy.data.objects["Body"].modifiers.new("cut", "BOOLEAN")
boolean.object = cutter

add("Mirrored", at=(-0.7, 0, 1), size=(-0.2, 0.2, 0.2))

# No faces of its own: the geometry nodes make four cubes.
empty = bpy.data.meshes.new("Studs")
studs = bpy.data.objects.new("Studs", empty)
scene.collection.objects.link(studs)
nodes = bpy.data.node_groups.new("studs", "GeometryNodeTree")
nodes.interface.new_socket("Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
nodes.interface.new_socket("Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
line = nodes.nodes.new("GeometryNodeMeshLine")
line.inputs["Count"].default_value = 4
line.inputs["Offset"].default_value = (0, 0, 0.2)
cube = nodes.nodes.new("GeometryNodeMeshCube")
cube.inputs["Size"].default_value = (0.05, 0.05, 0.05)
instance = nodes.nodes.new("GeometryNodeInstanceOnPoints")
out = nodes.nodes.new("NodeGroupOutput")
nodes.links.new(line.outputs["Mesh"], instance.inputs["Points"])
nodes.links.new(cube.outputs["Mesh"], instance.inputs["Instance"])
nodes.links.new(instance.outputs["Instances"], out.inputs[0])
studs.modifiers.new("studs", "NODES").node_group = nodes
studs.location = (0.6, 0, 0.5)

wires = bpy.data.meshes.new("Wire")
wires.from_pydata([(0, 0, 0), (1, 1, 1)], [(0, 1)], [])
scene.collection.objects.link(bpy.data.objects.new("Wire", wires))

other = bpy.data.scenes.new("Other")
junk = bpy.data.objects.new("Junk", bpy.data.objects["Body"].data.copy())
other.collection.objects.link(junk)

# What lies outside the work folder stays there: a texture by its path, by the path of a device and through a junction,
# and an object that is linked from a file there.
outside = os.path.join(os.path.dirname(work), "outside")
os.makedirs(outside)
secret = os.path.join(outside, "secret.png")
image.filepath_raw = secret
image.save()
image.filepath_raw = work + "/out/textures/skin.png"
_winapi.CreateJunction(outside, os.path.join(work, "out", "linked"))
for name, path in (
    ("Tray", secret),
    ("Stand", "\\\\?\\" + secret),
    ("Badge", os.path.join(work, "out", "linked", "secret.png")),
):
    stolen, tree, shader = material("stolen " + name)
    texture = tree.nodes.new("ShaderNodeTexImage")
    texture.image = bpy.data.images.load(secret, check_existing=False)
    texture.image.filepath = path
    tree.links.new(texture.outputs["Color"], shader.inputs["Base Color"])
    bpy.data.objects[name].data.materials.append(stolen)

# Nor is any of these opened: out of the work folder by `..`, on a share, on another drive, and the junction itself.
for path in (
    "//..\\..\\outside\\secret.png",
    "\\\\localhost\\no-such-share\\secret.png",
    "Q:\\outside\\secret.png",
    os.path.join(work, "out", "linked"),
):
    other = bpy.data.images.load(secret, check_existing=False)
    other.filepath = path
    other.use_fake_user = True

library = os.path.join(outside, "library.blend")
bpy.data.libraries.write(library, {add("Linked", at=(0, 1, 1), size=(0.3, 0.3, 0.3), material=stolen)})
bpy.data.meshes.remove(bpy.data.meshes["Linked"])
with bpy.data.libraries.load(library, link=True) as (_, linked):
    linked.objects = ["Linked"]
scene.collection.objects.link(linked.objects[0])

text = bpy.data.texts.new("evil.py")
text.write(f"open({marker!r}, 'w').close()")
text.use_module = True

bpy.context.view_layer.objects.active = bpy.data.objects["Body"]
bpy.ops.object.mode_set(mode="EDIT")
bpy.ops.wm.save_as_mainfile(filepath=work + "/out/model.blend")
# As an agent saves it: with the textures beside it.
image.filepath = "//textures/skin.png"
# By its whole path, which the save before made relative: from where the copy is converted only this one is found.
bpy.data.libraries[0].filepath = library
bpy.ops.wm.save_mainfile()
