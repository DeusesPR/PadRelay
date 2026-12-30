"""Render the native editor assembly with separate studio materials and hardware."""
import json
import math
import shutil
import sys
from pathlib import Path

import bmesh
import bpy
from mathutils import Matrix, Vector
from mathutils.bvhtree import BVHTree

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
from finishes import materials
from hardware import Fittings

args = sys.argv[sys.argv.index("--") + 1:]
dest = Path(args[0])
credits = Path(__file__).with_name("MODEL-CREDITS.txt")
shutil.copyfile(credits, dest / credits.name)
draft = "--draft" in args
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.engine = "CYCLES"
scene.cycles.samples = 8 if draft else 64
scene.cycles.use_denoising = True
scene.cycles.max_bounces = 4
scene.render.resolution_x = 2400
scene.render.resolution_y = 1680
scene.render.resolution_percentage = 45 if draft else 100
scene.render.image_settings.file_format = "PNG"
scene.world = bpy.data.worlds.new("Studio")
scene.world.color = (.02, .024, .032)
scene.view_settings.view_transform = 'AgX'
scene.view_settings.look = 'AgX - Medium High Contrast'
scene.render.use_persistent_data = True
bpy.context.preferences.filepaths.save_version = 0
if "--gpu" in args:
    cycles = bpy.context.preferences.addons["cycles"].preferences
    cycles.compute_device_type = "OPTIX"
    cycles.refresh_devices()
    for device in cycles.devices:
        device.use = device.type == "OPTIX"
    scene.cycles.device = "GPU"

mats = materials(dest)
groups = {}
for group in ["Housing", "Face controls", "Rear controls", "Hardware", "Studio"]:
    groups[group] = bpy.data.collections.new(group)
    scene.collection.children.link(groups[group])

paddles = {"r4", "l4", "r5", "l5"}
shoulders = {"rt", "lt", "rb", "lb"}
letters = {"a", "b", "x", "y"}
pads = {"lpad-click", "rpad-click"}


def finish(name, slot):
    if name == "Case":
        return {"body-front": "front", "body-rear": "rear", "a9a19a": "Nickel",
                "968f86": "Nickel", "535052": "Lip"}.get(slot, "Channel")
    if name in shoulders:
        return "Bell" if slot == "343437" else name[0].upper()
    if name in paddles:
        return "Paddle" if slot == "rear" else "Barrel"
    if name in letters:
        return "ABXY" if slot == "front" else "Barrel"
    if name == "D-pad":
        return "Rocker"
    if name == "quick":
        return "Lip" if slot == "front" else "Barrel"
    if name in pads:
        return "Touch surface" if slot == "front" else "Barrel"
    if name in {"ls", "rs"}:
        return {"front": "Cap", "body-front": "Thumb socket", "rubber": "Rubber",
                "262728": "Pivot", "292a2b": "Barrel", "252627": "Channel"}.get(slot, "Collar")
    return "Menu" if slot == "front" else "Barrel"


def fade(x):
    x = min(1., max(0., x))
    return x*x*(3-2*x)


def build(name, group, vertices, faces, surface):
    mesh = bpy.data.meshes.new(name)
    obj = bpy.data.objects.new(name, mesh)
    groups[group].objects.link(obj)
    mesh.from_pydata(vertices, [], faces)
    slots = {}
    for key in surface:
        if key not in slots:
            slots[key] = len(slots)
            mesh.materials.append(mats[key])
    mesh.polygons.foreach_set("material_index", [slots[key] for key in surface])
    mesh.polygons.foreach_set("use_smooth", [True] * len(faces))
    mesh.update()
    return obj


def housing_attributes(mesh):
    # Keep the texture pitch consistent across the rear of the grip.
    attrs = {name: [] for name in ("Traction", "Recess", "Print", "Inset")}
    wrap = []
    for v in mesh.vertices:
        x, y, z = v.co
        x = abs(x)
        rear = fade((y-.06)*6)
        grip = fade((x-1.28)*2.2) * fade((1.29-z)*2.2) * rear
        # The handle rolls away around its outer edge.
        wrap.extend((math.atan2(x-2.03, y-.15)*.61*336, z*168))
        attrs["Traction"].append(grip*.93)
        attrs["Print"].append(fade((.665-x)*8)*fade((z+.22)*13)*fade((.235-z)*15))
        cut = ((x-1.61)/.485)**4 + (max(0., 1.174-z)/.20)**3
        attrs["Recess"].append(fade((1.3-cut)*1.55) * fade((z-.932)*16) * fade((y+.39)*15))
        corner = math.hypot(max(0., x-1.26+.19*z), max(0., z+.105))
        panel = fade((.66-corner)*21)*fade((z+1.77)*3)*fade((-y-.03)*6)
        attrs["Inset"].append(max(panel, grip*.44))
    for name, data in attrs.items():
        mesh.attributes.new(name, "FLOAT", "POINT").data.foreach_set("value", data)
    loops = [wrap[2*loop.vertex_index+i] for loop in mesh.loops for i in (0,1)]
    mesh.uv_layers.new(name="Wrap").data.foreach_set("uv", loops)
    mesh.uv_layers["Artwork"].active_render = True


def part(name, triangles):
    vertices, faces, coords, surface = {}, [], [], []
    for tri in triangles:
        points = tri["Points"]
        face = [vertices.setdefault(tuple(round(c, 6) for c in p[:3]), len(vertices)) for p in points]
        if len(set(face)) < 3:
            continue
        faces.append(face)
        coords.extend(c for p in points for c in p[3:5])
        surface.append(finish(name, tri["Material"]))
    group = "Rear controls" if name in paddles | shoulders else "Face controls"
    obj = build(name, "Housing" if name == "Case" else group, list(vertices), faces, surface)
    mesh = obj.data
    mesh.uv_layers.new(name="Artwork").data.foreach_set("uv", coords)
    bm = bmesh.new()
    bm.from_mesh(mesh)
    bmesh.ops.remove_doubles(bm, verts=list(bm.verts), dist=.000025)
    bmesh.ops.recalc_face_normals(bm, faces=list(bm.faces))
    if name == "Case":
        # Smooth the short bevels without pulling the port or parting line down.
        shell = [v for v in bm.verts if v.link_faces and v.link_faces[0].material_index < 2]
        # Avoid flattening the last few columns across the outside of the grip.
        for i in range(15):
            bmesh.ops.smooth_vert(bm, verts=shell, factor=.42, use_axis_x=i<3, use_axis_y=True, use_axis_z=True)
        # Taper the smoothing at the shoulder blends.
        for i in range(24):
            t = i / 24
            blend = [v for v in shell if
                     (v.co.y > .18+.19*t and abs(v.co.z-.83)<.66-.39*t
                      and abs(abs(v.co.x)-1.63)<.8-.42*t)]
            bmesh.ops.smooth_vert(bm, verts=blend, factor=.47, use_axis_x=True, use_axis_y=True, use_axis_z=True)
    bm.to_mesh(mesh)
    bm.free()
    mesh.update()
    if name == "Case":
        housing_attributes(mesh)
        return obj
    center = sum((Vector(p) for p in obj.bound_box), Vector()) / 8
    if name in shoulders and name.endswith("t"):
        center.y, center.z = .16128, 1.43824
    for v in mesh.vertices:
        v.co -= center
    obj.location = center
    return obj


def aim(obj, position, target=(0, 0, -.042)):
    obj.location = position
    obj.rotation_euler = (Vector(target) - obj.location).to_track_quat("-Z", "Y").to_euler()


def softbox(name, pos, power, width, height, color=(1., 1., 1.)):
    light = bpy.data.lights.new(name, "AREA")
    light.shape = "RECTANGLE"
    light.energy, light.size, light.size_y = power, width, height
    light.color = color
    obj = bpy.data.objects.new(name, light)
    groups["Studio"].objects.link(obj)
    aim(obj, pos)
    obj.visible_glossy = "fill" not in name


def frame_matrix(frame):
    basis = Matrix(frame[:3]).transposed().to_4x4()
    basis.translation = frame[3]
    return basis


def animate(poses):
    scene.frame_end = 72
    for label, frame in [("Rest",1), ("Right",17), ("Left",41), ("Release",65)]:
        scene.timeline_markers.new(label, frame=frame)
    for name, (rest, pressed) in poses.items():
        obj = bpy.data.objects[name]
        obj.rotation_mode = "QUATERNION"
        base = Matrix.Translation(obj.location)
        delta = frame_matrix(pressed) @ frame_matrix(rest).inverted()
        start = 1 if name.startswith("r") else 25
        for frame, transform in [(start, base), (start+16, delta @ base),
                                 (start+24, delta @ base), (start+40, base)]:
            obj.matrix_world = transform
            obj.keyframe_insert("location", frame=frame)
            obj.keyframe_insert("rotation_quaternion", frame=frame)


def render(view, pos, frames, scale=6.24):
    cam = bpy.data.cameras.new(view)
    cam.type, cam.ortho_scale = "ORTHO", scale
    scene.camera = bpy.data.objects.new(view, cam)
    groups["Studio"].objects.link(scene.camera)
    aim(scene.camera, pos)
    for name, frame in frames:
        scene.frame_set(frame)
        scene.render.filepath = str(dest / (("test-" if draft else "") + name + ".png"))
        bpy.ops.render.render(write_still=True)


parts = json.loads((dest / "mesh.json").read_text())
poses = json.loads((dest / "poses.json").read_text())
case = part("Case", parts.pop("Case"))
tree = BVHTree.FromPolygons([v.co for v in case.data.vertices],
                            [f.vertices[:] for f in case.data.polygons], all_triangles=True)
hardware = Fittings(tree, build)
hardware.fittings()
for name, triangles in parts.items():
    obj = part(name, triangles)
    if name in letters:
        hardware.ink(obj, name.upper())
    if name == "quick":
        hardware.quick_dots(obj)
    if name not in shoulders | {"ls","rs"}:
        hardware.bezel(name, triangles, name in paddles, name in pads)
animate(poses)
softbox("Overhead", (0, -.6, 6), 345, 6, 1.2)
softbox("Key", (-1.1, -4, 5.9), 640, 5.35, 1.38, (1., .975, .95))
softbox("Back", (0, 4.9, 5.4), 370, 5.9, 2.35)
softbox("Left strip", (-5, .45, .55), 290, 1.25, 5.2, (.90, .95, 1.))
softbox("Right strip", (5, .45, .55), 290, 1.25, 5.2, (.90, .95, 1.))
softbox("Front fill", (0, -6, .4), 185, 5., 3)
softbox("Rear fill", (0, 6, 1), 174, 5., 3)
softbox("Bounce", (0, 0, -5), 210, 4, 1.6)
softbox("Edge", (1.5, -3.75, -4.25), 95, 3.9, .32)

render("Front", (0, -10, -3.8), [("front", 1)])
render("Rear", (0, 10, 2.3), [("rear", 1), ("pressed", 24)] if not draft else [("rear", 1)])
if draft:
    render("Angle", (-5, 10, 4.55), [("angle",24)], 6.84)
else:
    render("Detail", (-5, 10, 4.55), [("detail", 1), ("detail-pressed", 24)], 6.84)
    render("Three-quarter", (5, -10, 3.9), [("three-quarter", 1)], 6.84)
    scene.camera = bpy.data.objects["Rear"]
    for screen in bpy.data.screens:
        for area in screen.areas:
            if area.type == "VIEW_3D":
                area.spaces.active.region_3d.view_perspective = "CAMERA"
                area.spaces.active.overlay.show_overlays = False
                area.spaces.active.shading.color_type = "MATERIAL"
    scene.frame_set(1)
    scene.render.filepath = "//frames/"
    scene.cycles.device = "CPU"
    bpy.data.texts.new(credits.name).write(credits.read_text(encoding="utf-8"))
    bpy.ops.file.pack_all()
    bpy.ops.wm.save_as_mainfile(filepath=str(dest / "PadRelay.blend"), compress=True)
