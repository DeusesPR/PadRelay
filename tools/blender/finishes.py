"""Studio materials. Keep the HD artwork in UV space and the grain in part space."""
from pathlib import Path

import bpy

ART = Path(__file__).resolve().parents[2] / "standalone" / "art"


def rgb(v):
    return (v, v * 1.012, v * 1.045, 1) if isinstance(v, (float, int)) else (*v, 1)


class Finish:
    def __init__(self, name, color, roughness, specular=.34, metal=0.):
        self.mat = bpy.data.materials.new(name)
        self.mat.diffuse_color = rgb(color)
        self.mat.use_nodes = True
        self.tree = self.mat.node_tree
        self.bsdf = self.tree.nodes.get("Principled BSDF")
        self.bsdf.location = (50, 300)
        self.bsdf.inputs["Base Color"].default_value = rgb(color)
        self.bsdf.inputs["Roughness"].default_value = roughness
        self.bsdf.inputs["Specular IOR Level"].default_value = specular
        self.bsdf.inputs["Metallic"].default_value = metal

    def node(self, kind, x, y):
        node = self.tree.nodes.new("ShaderNode" + kind)
        node.location = (x, y)
        return node

    def input(self, node, key, value):
        if isinstance(value, bpy.types.NodeSocket):
            self.tree.links.new(value, node.inputs[key])
        else:
            node.inputs[key].default_value = value

    def image(self, file, x=-1200, y=400):
        node = self.node("TexImage", x, y)
        node.image = bpy.data.images.load(str(file), check_existing=True)
        node.interpolation = "Cubic"
        return node.outputs["Color"]

    def attribute(self, name, x, y):
        attr = self.node("Attribute", x, y)
        attr.attribute_name = name
        return attr.outputs["Fac"]

    def mix(self, weight, a, b, x=-260, y=380):
        node = self.node("MixRGB", x, y)
        for i, value in enumerate((weight, a, b)):
            self.input(node, i, value)
        return node.outputs[0]

    def remap(self, value, lo, hi, start, end, x=-650, y=500):
        node = self.node("MapRange", x, y)
        for i, v in enumerate((value, lo, hi, start, end)):
            self.input(node, i, v)
        return node.outputs[0]

    def grain(self, strength=.22, scale=320., grip=False):
        uv = self.node("TexCoord", -1450, -140)
        noise = self.node("TexNoise", -1190, -140)
        self.input(noise, "Vector", uv.outputs["Object"])
        self.input(noise, "Scale", scale)
        self.input(noise, "Detail", 2.)
        height = noise.outputs["Fac"]
        if grip:
            # The second UV set follows the rounded handle rather than the photo.
            uv = self.node("UVMap", -1460, -670)
            uv.uv_map = "Wrap"
            grid = self.node("SeparateXYZ", -1220, -660)
            self.input(grid, 0, uv.outputs[0])
            dots = self.node("Math", -760, -650)
            dots.operation = "MULTIPLY"
            for i in range(2):
                wave = self.node("Math", -990, -540-i*180)
                wave.operation = "COSINE"
                self.input(wave, 0, grid.outputs[i])
                self.input(dots, i, wave.outputs[0])
            raised = self.remap(dots.outputs[0], .1, 1., .18, .98, -550, -650)
            height = self.mix(self.attribute("Traction", -790, -270), height, raised, -350, -420)
        self.bump(height, strength)

    def bump(self, height, strength):
        bump = self.node("Bump", -155, -165)
        self.input(bump, "Height", height)
        self.input(bump, "Strength", strength)
        self.input(bump, "Distance", .0045)
        self.input(self.bsdf, "Normal", bump.outputs[0])

    def color(self, socket):
        self.input(self.bsdf, "Base Color", socket)


def housing(side):
    f = Finish("Housing / " + side, .035, .49)
    # Vary the resin across the grip and panel, with the original label on the back.
    color = f.mix(f.attribute("Inset", -1270, 480), rgb(.035), rgb(.016), -980, 500)
    if side == "rear":
        label = f.image(ART / "rear.png", -1260, 1040)
        printed = f.remap(label, .0009, .006, .001, .035, -860, 1040)
        color = f.mix(f.attribute("Print", -970, 760), color, printed, -600, 740)
    f.color(f.mix(f.attribute("Recess", -530, 390), color, rgb(.0016)))
    f.grain(.54, 228, side == "rear")
    return f.mat


def materials(folder):
    mats = {side: housing(side) for side in ["front", "rear"]}
    for name, base, rough, power, grain in [
        ("Channel", .0018, .45, .08, 0), ("Gasket", .006, .32, .18, 0),
        ("Lip", .024, .39, .34, .12), ("Touch surface", .016, .52, .21, .47),
        ("Rocker", .0028, .18, .31, 0), ("Barrel", .006, .235, .29, 0),
        ("Bell", .0035, .155, .5, 0), ("Thumb socket", .022, .41, .28, .18),
        ("Pivot", .009, .26, .24, 0), ("Collar", .019, .255, .36, 0),
        ("Screw", .009, .34, .33, 0), ("Bridge", .031, .46, .35, .24),
    ]:
        f = Finish(name, base, rough, power)
        if grain:
            f.grain(grain, 175)
        mats[name] = f.mat
    mats["Brass"] = Finish("Contact / gold", (.86, .53, .16), .29, .5, .72).mat
    mats["Nickel"] = Finish("Connector / nickel", .32, .26, .5, .82).mat
    led = Finish("Status LED", .9, .2)
    led.input(led.bsdf, "Emission Color", (1, .99, .97, 1))
    led.input(led.bsdf, "Emission Strength", 7.)
    mats["LED"] = led.mat
    for name, file, low, high, rough, grain in [
        ("Menu", ART/"front.png", .028, .51, .36, .1),
        ("Paddle", ART/"rear.png", .002, .061, .45, .2),
        ("L", folder/"left.png", .001, .046, .48, .21),
        ("R", folder/"right.png", .001, .046, .48, .21),
    ]:
        f = Finish(name, .04, rough, .205)
        f.grain(grain)
        lo, hi = {"Paddle": (.001, .023), "Menu": (.25, .44)}.get(name, (.007, .031))
        value = f.remap(f.image(file), lo, hi, low, high)
        if name in ("L", "R"):
            f.input(f.bsdf, "Specular IOR Level", f.remap(value, .001, .045, .006, .165, -370, 720))
        f.color(value)
        mats[name] = f.mat
    f = Finish("Thumb grip", .013, .56, .21)
    pattern = f.image(folder / "rubber.png")
    f.bump(f.remap(pattern, .003, .03, 0., 1.), .93)
    mats["Rubber"] = f.mat
    f = Finish("Brushed cap", .28, .35, .38, .35)
    f.color(f.remap(f.image(ART/"front.png"), .012, .43, .022, .29))
    f.grain(.08, 480)
    mats["Cap"] = f.mat
    f = Finish("Gloss keys", .003, .17, .39)
    f.input(f.bsdf, "Coat Weight", .24)
    f.input(f.bsdf, "Coat Roughness", .11)
    mats["White"] = Finish("Soft white", .44, .38).mat
    mats["Ink"] = Finish("Pad print", (.099, .103, .113), .32, .14).mat
    mats["ABXY"] = f.mat
    return mats
