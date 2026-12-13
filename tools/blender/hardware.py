"""Fitted hardware for the Blender study, in the same coordinates as the shell."""
from math import cos, sin, tau

import bmesh
import bpy
from mathutils import Vector
from mathutils.bvhtree import BVHTree


def loop(x, z, r, half=0., steps=80, star=False):
    result = []
    for i in range(steps):
        a = tau*(i+.5)/steps
        d = r*(1+.135*cos(a*6)) if star else r
        result.append((x + d*cos(a) + (half if cos(a)>0 else -half), z + d*sin(a)))
    return result


class Fittings:
    def __init__(self, tree, build):
        self.tree = tree
        self.build = build

    def surface(self, x, z, side):
        hit, _, _, _ = self.tree.ray_cast((x, side*2, z), (0, -side, 0))
        if hit is None:
            raise ValueError(f"Fitting outside shell at {x}, {z}")
        return hit.y

    def rings(self, name, side, bands, cap=False):
        vertices, faces, finishes = [], [], []
        for ring, offset, material in bands:
            start, size = len(vertices), len(ring)
            for x, z in ring:
                vertices.append((x, self.surface(x,z,side)+side*offset, z))
            if start:
                for i in range(size):
                    a, b = start+i, start+(i+1)%size
                    face = (a-size, b-size, b, a)
                    faces.append(face if side < 0 else face[::-1])
                    finishes.append(material)
        if cap:
            center = sum((Vector(v) for v in vertices[-size:]), Vector())/size
            center.y = self.surface(center.x,center.z,side)+side*offset
            vertices.append(center)
            for i in range(size):
                face = (start+i, start+(i+1)%size, len(vertices)-1)
                faces.append(face if side < 0 else face[::-1])
                finishes.append(material)
        return self.build(name, "Hardware", vertices, faces, finishes)

    def bezel(self, name, tris, rear, wide):
        # Follow the real cap perimeter, including concave edges and the handed
        # paddle shapes. Project every band onto the curved handle independently.
        if name == "D-pad":
            side = [t for t in tris if t["Material"] == "101115"][1::2]
        else:
            side = tris[:160:2]
        edge = [Vector((t["Points"][1][0], t["Points"][1][2])) for t in side]
        if sum(p.x*q.y-p.y*q.x for p,q in zip(edge,edge[1:]+edge[:1]))<0:
            edge.reverse()
        normals = []
        for i in range(len(edge)):
            tangent = (edge[(i+1)%len(edge)]-edge[i-1]).normalized()
            normals.append(Vector((tangent.y,-tangent.x)))
        width = .028 if rear else .023 if wide else .013
        section = [(1.42, -.004, "Lip"), (1.13, .003, "Lip"), (.96,.004,"Lip"),
                   (.77,.0028,"Gasket"), (.68,.0017,"Channel"), (-1.5,.002,"Channel")]
        self.rings(name+" / seat", 1 if rear else -1,
                   [([p+n*width*k for p,n in zip(edge,normals)],h,m) for k,h,m in section])

    def quick_dots(self, obj):
        mesh = obj.data
        cap = BVHTree.FromPolygons([v.co for v in mesh.vertices],
                                   [p.vertices[:] for p in mesh.polygons])
        for x in (-.088, 0, .088):
            points = []
            for px, pz in loop(x, 0., .0175, steps=32):
                hit, _, _, _ = cap.ray_cast((px,-1,pz), (0,1,0))
                points.append((px, hit.y-.0008, pz))
            dot = self.build("Quick / ink", "Face controls", points, [list(range(len(points)))], ["White"])
            dot.parent = obj

    def ink(self, obj, symbol):
        # Fit the legend to the curved key instead of reflecting the softbox
        # from the source photograph for a second time.
        mesh = obj.data
        cap = BVHTree.FromPolygons([v.co for v in mesh.vertices],
                                   [p.vertices[:] for p in mesh.polygons])
        font = bpy.data.curves.new(symbol, "FONT")
        font.body = symbol
        font.offset = .012
        src = bpy.data.objects.new("Letter", font)
        bpy.context.scene.collection.objects.link(src)
        deps = bpy.context.evaluated_depsgraph_get()
        glyph = bpy.data.meshes.new_from_object(src.evaluated_get(deps))
        bpy.data.objects.remove(src, do_unlink=True)
        bpy.data.curves.remove(font)
        bm = bmesh.new()
        bm.from_mesh(glyph)
        bmesh.ops.remove_doubles(bm, verts=list(bm.verts), dist=.00001)
        bmesh.ops.subdivide_edges(bm, edges=list(bm.edges), cuts=5, use_grid_fill=True)
        bm.to_mesh(glyph)
        bm.free()
        x0, x1 = min(v.co.x for v in glyph.vertices), max(v.co.x for v in glyph.vertices)
        y0, y1 = min(v.co.y for v in glyph.vertices), max(v.co.y for v in glyph.vertices)
        for v in glyph.vertices:
            x = ((v.co.x-x0)/(x1-x0)-.5)*(.112 if symbol=="B" else .131)
            z = ((v.co.y-y0)/(y1-y0)-.5)*.142
            hit, _, _, _ = cap.ray_cast((x,-1,z), (0,1,0))
            v.co = x, hit.y-.0006, z
        glyph.update()
        letter = self.build("Ink "+symbol, "Face controls", [v.co for v in glyph.vertices],
                            [p.vertices[:] for p in glyph.polygons], ["Ink"]*len(glyph.polygons))
        letter.parent = obj
        bpy.data.meshes.remove(glyph)

    def fastener(self, x, z):
        self.rings("T6 / %.2f %.2f" % (x,z), 1, [
            (loop(x,z,.091),-.003,"Lip"), (loop(x,z,.082),.004,"Lip"),
            (loop(x,z,.074),.003,"Gasket"), (loop(x,z,.061),.002,"Channel"),
            (loop(x,z,.057),.005,"Screw"), (loop(x,z,.048),.007,"Screw"),
            (loop(x,z,.033,star=True),.007,"Screw"), (loop(x,z,.027,star=True),.002,"Channel"),
            (loop(x,z,.019,star=True),.001,"Channel")], True)

    def fittings(self):
        # Layout checked against Valve's Steam Controller drawing, sheet 2.
        for side in [-1, 1]:
            for x,z in ((.706,1.285),(2.05,.59),(2.23,-1.33)):
                self.fastener(side*x,z)
        self.fastener(0,-.89)
        z = 1.285
        self.rings("Charging recess", 1, [
            (loop(0,z,.104,.222),-.003,"Lip"), (loop(0,z,.098,.222),.004,"Lip"),
            (loop(0,z,.091,.222),.002,"Channel"), (loop(0,z,.083,.222),.003,"Channel"),
            (loop(0,z,.079,.222),.008,"Bridge"), (loop(0,z,.07,.222),.009,"Bridge")], True)
        for x in [-.222,0,.222]:
            self.rings("Puck contact", 1, [
                (loop(x,z,.051),.007,"Gasket"), (loop(x,z,.046),.012,"Gasket"),
                (loop(x,z,.043),.015,"Brass"), (loop(x,z,.039),.018,"Brass"),
                (loop(x,z,.033),.018,"Brass")], True)
        self.rings("Status", -1, [
            (loop(0,1.5,.046),-.001,"Lip"), (loop(0,1.5,.038),.003,"Lip"),
            (loop(0,1.5,.032),.003,"Gasket"), (loop(0,1.5,.027),.005,"LED"),
            (loop(0,1.5,.022),.006,"LED")], True)
