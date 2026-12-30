# /// script
# requires-python = ">=3.12"
# dependencies = ["fast-simplification==0.2.0", "numpy==2.6.0", "libigl==2.6.3", "scipy", "pillow"]
# ///
"""Convert a local copy of Valve's April 2026 exterior. Never run in a release build."""
import argparse
import hashlib
import shutil
import struct
from pathlib import Path

import fast_simplification
import igl
import igl.triangle
import numpy as np
from PIL import ImageFont
from scipy.spatial import cKDTree
from scipy.sparse import csr_matrix
from scipy.sparse.csgraph import connected_components

SOURCE = "sc_solid_stl_20260429.stl"
SHA256 = "c4f485ea749e27619b3abf53ee181f4551cb8f452be0a5d90091113eb73b79b5"
CREDIT = """Steam Controller exterior, copyright 2026 Valve Corporation.
Source https://gitlab.steamos.cloud/SteamHardware/SteamController
sc_solid_stl_20260429.stl at e10919b4b86249817aaca1160aa136ef5622c533
PadRelay adaptation: decimated, reoriented and segmented for display.
Added normals, ambient shading and control zones. Extended the exposed
stick curvature into estimated recessed sockets for animated views.
Display details based on Valve's April 2026 reference drawing include
the joint, USB-C opening, estimated inserts and non-unique model markings.
Original and adaptation licensed under CC BY-NC-SA 4.0.
https://creativecommons.org/licenses/by-nc-sa/4.0/
Noncommercial use only. Keep these credits and the license with the model.
This optional asset is separate from the GPL application.
No association with or endorsement by Valve. For display, not manufacture.
"""


def simplify(stl):
    raw = stl.read_bytes()
    if hashlib.sha256(raw).hexdigest() != SHA256:
        raise ValueError(f"Expected Valve's unmodified {SOURCE}")
    count, = struct.unpack_from("<I", raw, 80)
    triangles = np.ndarray((count, 3, 3), dtype="<f4", buffer=raw, offset=96, strides=(50, 12, 4))
    flat = triangles.reshape(-1, 3).copy()
    flat[flat == 0] = 0  # Weld negative zero as well.
    _, ix, inv = np.unique(flat.view("V12").ravel(), return_index=True, return_inverse=True)
    return fast_simplification.simplify(
        flat[ix].astype(float), inv.reshape(-1, 3).astype("int32"), target_count=78000, agg=5
    )


def controls(points, faces):
    # Valve supplies one closed shell. Follow the creases around caps rather
    # than drawing circles over the shell or clipping at a fixed depth.
    normals = igl.per_face_normals(points, faces, np.zeros(3))
    adjacent, _ = igl.triangle_triangle_adjacency(faces)
    i, j = np.nonzero((normals[adjacent] * normals[:, None]).sum(2) > .96)
    graph = csr_matrix((np.ones(len(i)), (i, adjacent[i, j])), (len(faces), len(faces)))
    _, groups = connected_components(graph, directed=False)
    centers = points[faces].mean(1)
    x, depth, y = centers.T
    ids = np.full(len(faces), 127, dtype=np.uint8)
    # Approximate landmarks in STL coordinates identify each connected patch.
    landmarks = {
        0: (49, 0, 29), 1: (58, -1, 20), 2: (40, 1, 20), 3: (49, 0, 11),
        8: (-28, 0, 9), 9: (28, 0, 9), 10: (0, 0, 20), 11: (-49, 0, 20),
        19: (0, -6, 62),
    }
    for side in (-1, 1):
        right = int(side > 0)
        landmarks.update({
            4 + right: (47 * side, -14, -2),
            16 - right: (41 * side, -37, 54),
            18 - right: (48 * side, -46, 75),
            21 - right: (30 * side, -7, 62),
            22 + right: (48 * side, -33, 4),
        })
    for group in np.flatnonzero(np.bincount(groups) > 290):
        mask = groups == group
        center = centers[mask].mean(0)
        for control, target in landmarks.items():
            if np.linalg.norm(center - target) < 3:
                ids[mask] = control
                break

    # The recessed lettering forms extra patches inside each paddle.
    shell = np.bincount(groups).argmax()
    for key in (15, 16, 17, 18):
        paddle = points[faces[ids == key]].reshape(-1, 3)
        inside = ((centers >= paddle.min(0)) & (centers <= paddle.max(0))).all(1)
        ids[inside & (groups != shell) & (ids == 127)] = key

    # Simplification can leave tiny facets inside a button classified as
    # case. Keep a face with its button when all three vertices belong to it.
    for key in (0, 1, 2, 3, 4, 5, 8, 9, 10, 19, 22, 23):
        on_button = np.isin(faces, faces[ids == key]).all(1)
        ids[on_button & (ids == 127)] = key

    sticks = (np.hypot(abs(x) - 23, y - 31.5) < 9) & (depth > .04)
    ids[sticks] = 6 + (x[sticks] > 0)
    ids[(np.hypot(x, y-8.7) < .72) & (depth > -1)] = 126  # Indicator
    for contact in (-6.6, 0, 6.6):
        ids[(np.hypot(x-contact, y-11) < 1.3) & (depth < -28)] = 125
    return ids


def zones(surface, faces, ids):
    # Sensors and trigger stages have no physical seam. Split the triangles
    # along their boundaries so highlights follow the edge from every angle.
    def grip(x, depth, y):
        radius = np.hypot(abs(x)-68-.15*(y-67), np.maximum(abs(y-67)-12, 0))
        return np.maximum(depth + 36, radius-5.5)

    # Midline of the two case halves on sheet 1 (STL coordinates, mm).
    def joint(x, depth, y):
        profile = np.interp(y, [5, 12, 23, 34, 45, 55, 65, 76, 89, 98, 105],
                            [8, 7.65, 6.7, 4.8, 1.73, -2.1, -6.5, -11.4, -15.1, -16.2, -16.45])
        return depth + 24 - profile

    x, _, y = surface[faces, :3].mean(1).T
    side = (abs(x) > 55) & (y > 5) & (x * surface[faces, 3].mean(1) > -25)
    ids[side & (ids == 127)] = 123
    for keys, distance in [
        ([123], lambda *p: joint(*p) - .18),
        ([123], lambda *p: joint(*p) + .18),
        ([127, 123], grip),
        ([22, 23], lambda x, d, y: abs(x)-45),
        ([11], lambda x, d, y: x+49-(y-20)),
        ([11], lambda x, d, y: x+49+(y-20)),
    ]:
        dist = distance(*surface[:, :3].T)
        sides = dist[faces] < 0
        cut = np.isin(ids, keys) & sides.any(1) & ~sides.all(1)
        points, triangles, tags = [], [], []
        edges = {}
        for face, tag, inside in zip(faces[cut], ids[cut], sides[cut]):
            # Start at the lone vertex on one side. Preserve the winding.
            start = np.flatnonzero(inside == (inside.sum() == 1))[0]
            a, b, c = np.roll(face, -start)
            crossings = []
            for end in (b, c):
                edge = tuple(sorted((a, end)))
                if edge not in edges:
                    weight = dist[a] / (dist[a] - dist[end])
                    edges[edge] = len(surface) + len(points)
                    points.append(surface[a] + weight * (surface[end] - surface[a]))
                crossings.append(edges[edge])
            u, v = crossings
            triangles.extend([(a, u, v), (u, b, c), (u, c, v)])
            tags.extend([tag] * 3)
        if triangles:
            surface = np.vstack([surface, points])
            faces = np.vstack([faces[~cut], triangles])
            ids = np.append(ids[~cut], tags)

    x, depth, y = surface[faces, :3].mean(1).T
    gap = joint(*surface[:, :3].T)[faces].mean(1)
    ids[(ids == 123) & (abs(gap) > .18)] = 127
    handles = (ids == 127) & (grip(*surface[:, :3].T)[faces].mean(1) < 0)
    ids[handles] = 28 + (x[handles] > 0)
    ids[np.isin(ids, [22, 23]) & (abs(x) < 45)] += 2
    rocker = ids == 11
    dx, dy = x + 49, y - 20
    ids[rocker] = np.where(abs(dx) > abs(dy), np.where(dx < 0, 13, 14),
                           np.where(dy < 0, 11, 12))[rocker]
    if any((ids == k).sum() < 50 for k in [*range(26), 28, 29]):
        raise ValueError("Incomplete control segmentation")
    return surface, faces, ids


def sockets(surface, faces, ids):
    # Valve closes each gap with a flat annulus. Continue the measured dome
    # below the rim so it can turn without dragging the housing along.
    for tag, cx in [(6, -23), (7, 23)]:
        center = np.array([cx, -10.6, 31.5])
        x, depth, y = (surface[:, :3] - center).T
        radius = np.hypot(x, y)
        flat = (radius < 9.56) & (abs(depth - 10.6) < .01)
        fill = (ids == 127) & flat[faces].all(1)
        ball = np.intersect1d(faces[ids == tag], faces[fill])
        wall = np.setdiff1d(faces[fill], ball)
        if (len(ball) < 32 or len(wall) < 20 or fill.sum() != len(ball) + len(wall)
                or not np.allclose(radius[ball], 6.43, atol=.05)
                or not np.allclose(radius[wall], 9.5, atol=.05)):
            raise ValueError("Unexpected thumbstick boundary")
        faces, ids = faces[~fill], ids[~fill]
        surface[ball, 3:6] = (surface[ball, :3] - center) / 12.4
        for part, loop in [(tag, ball), (127, wall)]:
            prev = loop[np.argsort(np.arctan2(y[loop], x[loop]))]
            radial = np.column_stack([x[prev], np.zeros(len(prev)), y[prev]]) / radius[prev, None]
            # The ball extends past the opening even at full stick travel.
            profile = [(9.05, 10.25), (9.05, 5.6)] if part == 127 else [
                (r, np.sqrt(12.4**2 - r**2)) for r in (7.4, 8.4, 9.3, 10.1, 10.9, 11.5, 12.)]
            for r, h in profile:
                offset = r * radial + [0, h, 0]
                normal = -radial if part == 127 else offset / 12.4
                shade = .98 if part == 127 else .58
                strip = np.column_stack([center + offset, normal, np.full(len(prev), shade)])
                nxt = np.arange(len(prev)) + len(surface)
                surface = np.vstack([surface, strip])
                a, b = prev, np.roll(prev, -1)
                c, d = nxt, np.roll(nxt, -1)
                quads = np.vstack([np.column_stack([a, b, c]), np.column_stack([c, b, d])])
                faces = np.vstack([faces, quads if part == tag else quads[:, ::-1]])
                ids = np.append(ids, np.full(len(quads), part, dtype=np.uint8))
                prev = nxt
    for tag in (6, 7):
        if np.intersect1d(faces[ids == tag], faces[ids == 127]).size:
            raise ValueError("Stick still attached to housing")
    return surface, faces, ids


def hardware(surface, faces, ids):
    # Display coordinates, mm. Both work planes face the camera and use
    # clockwise contours in screen space. The shell keeps its original UVs.
    points, triangles, tags = [surface], [faces], [ids]
    count = len(surface)

    def add(tris, tag=124):
        triangles.append(tris)
        tags.append(np.full(len(tris), tag, dtype=np.uint8))

    def ring(xyz, normal, value, previous=None):
        nonlocal count
        indices = np.arange(len(xyz)) + count
        count += len(xyz)
        points.append(np.column_stack([xyz, np.broadcast_to(normal, xyz.shape),
                                       np.broadcast_to(1 - value, len(xyz))]))
        if previous is not None:
            a, b = previous, np.roll(previous, -1)
            c, d = indices, np.roll(indices, -1)
            add(np.vstack([np.column_stack([a, c, b]), np.column_stack([b, c, d])]))
        return indices

    def fill(loop):
        add(np.column_stack([np.full(len(loop)-2, loop[0]), loop[2:], loop[1:-1]]))

    # Remove the solid patch. Constrain the new triangulation to every old
    # boundary edge so the opening cannot leave slivers in the curved shell.
    x, y, z = surface[:, :3].T
    patch = (abs(x) < 5.7) & (abs(z - 9.05) < 2.85) & (y < -50)
    cut = (ids == 127) & patch[faces].any(1)
    edge = igl.boundary_loop(faces[cut]).ravel()
    if len(edge) < 8 or np.any(y[edge] > -48):
        raise ValueError("Unexpected USB-C boundary")
    triangles[0], tags[0] = faces[~cut], ids[~cut]
    angle = np.linspace(-np.pi/2, np.pi/2, 17)
    angle = np.r_[angle, angle + np.pi]
    side = np.repeat([1., -1.], 17)

    def slot(width, height, level, value, previous=None, center=9.05):
        u = side * (width - height) / 2 + height / 2 * np.cos(angle)
        v = center + height / 2 * np.sin(angle)
        # The top shell slopes away from the connector.
        outer = -52.64 - .218 * (v - 9.05) + .014 * (v - 9.05)**2
        h = outer if level is None else np.full_like(v, level)
        normal = [0, -1, -.218] if level is None else [0, -1, 0]
        return ring(np.column_stack([u, h, v]), normal, value, previous)

    lip = slot(9.6, 3.8, None, .96)
    boundary = np.r_[edge, lip]
    plane = np.vstack([surface[edge], points[-1]])[:, [0, 2]]
    a = np.arange(len(plane))
    segments = np.column_stack([a, np.r_[np.roll(a[:len(edge)], -1), np.roll(a[len(edge):], -1)]])
    vertices, tris, *_ = igl.triangle.triangulate(plane, segments, np.array([[0., 9.05]]), flags="pQ")
    if not np.array_equal(vertices, plane) or len(tris) != len(plane):
        raise ValueError("USB-C aperture changed the shell boundary")
    add(boundary[tris[:, ::-1]], 127)
    # Metal shield, dark cavity and insulated tongue from sheet 2.
    edge = slot(9.57, 3.78, -52.08, .018, lip)
    wall = slot(9.10, 3.32, -52.06, .025, edge)
    rim = slot(8.94, 3.14, -52.04, .64 + .22*np.sin(angle), wall, 9.12)
    throat = slot(8.60, 2.84, -52.04, .83 + .12*np.cos(angle), rim, 9.12)
    inside = slot(8.59, 2.83, -51.98, .03, throat, 9.12)
    fill(slot(8.59, 2.83, -48.4, .018, inside, 9.12))
    tongue = slot(6.7, .6, -48.42, .07, center=9.12)
    fill(slot(6.62, .56, -51.25, .16, tongue, 9.12))

    # Bore floors in Valve's solid. The screw heads sit below the back skin.
    theta = np.arange(36) * np.pi / 18
    for cx, cy, floor in [(21, -38.6, 2.3), (61, -18.1, 4.4), (66.5, 39.15, -23.5), (0, 26.7, .8)]:
        for sign in (-1, 1) if cx else (1,):
            star = .73 + .13 * np.cos(6 * theta)
            loop = None
            glint = .08 + .25 * np.maximum(0, -np.sin(theta + .5))**5
            for radius, height, value in [(1.85, .03, .03), (1.85, 1., .04), (1.6, 1.29, glint),
                                          (star, 1.36, .075), (star, .36, .012)]:
                xyz = np.column_stack([sign*cx - radius*np.cos(theta), cy + radius*np.sin(theta),
                                       np.full_like(theta, floor - height)])
                loop = ring(xyz, [0, 0, -1], value, loop)
            # The six-lobed recess is concave. Fan from its centre.
            centre = ring(np.array([[sign*cx, cy, floor-.36]]), [0, 0, -1], .012)[0]
            add(np.column_stack([np.full(len(loop), centre), np.roll(loop, -1), loop]))
    return np.vstack(points), np.vstack(triangles), np.concatenate(tags)


def markings():
    # Rasterize model-wide text with the editor's font. No serial or unit code.
    path = str(Path(__file__).resolve().parents[1] / "rust/assets/fonts/Inter.ttf")
    ink = np.zeros((160, 512), np.uint8)

    def stamp(font, line, cx, cy):
        mask = font.getmask(line, "L")
        w, h = mask.size
        x, y = cx - w // 2, cy - h // 2
        ink[y:y+h, x:x+w] = np.asarray(mask).reshape(h, w)

    font = ImageFont.truetype(path, 18)
    font.set_variation_by_name("SemiBold")
    stamp(font, "Model 1011     Valve Corporation", 256, 19)
    stamp(font, "IC: 20207-1011       FCC ID: 2AES4-1011", 256, 49)
    font = ImageFont.truetype(path, 72)
    font.set_variation_by_name("Bold")
    for i, name in enumerate(("L1", "R1", "L2", "R2")):
        stamp(font, name, i * 128 + 64, 120)
        # Read with the triggers above the bumpers, as on the retail shell.
        tile = ink[80:, i * 128:(i + 1) * 128]
        tile[:] = tile[::-1, ::-1] * .62
    return ink.tobytes()


def shoulder_normals(points, normals):
    # Fit each smooth patch in its tangent plane. Triangle area weights
    # alone bias the highlights toward the long faces along each bevel.
    near = cKDTree(points).query(points, k=min(40, len(points)))[1]
    tangent = np.cross(normals, np.eye(3)[np.argmin(abs(normals), axis=1)])
    tangent /= np.linalg.norm(tangent, axis=1)[:, None]
    bitangent = np.cross(normals, tangent)
    result = normals.copy()
    for i, group in enumerate(near):
        # Keep the opposing faces of the trigger and bumper separate.
        group = group[normals[group] @ normals[i] > .8]
        if len(group) < 8:
            continue
        x, y, z = np.array([tangent[i], bitangent[i], normals[i]]) @ (points[group] - points[i]).T
        w = np.exp(-(x*x + y*y) / 2.25)
        a = np.column_stack([x, y, x*x, x*y, y*y, np.ones_like(x)])
        fit, _, _, sv = np.linalg.lstsq(a * w[:, None], z*w, rcond=None)
        # Keep the original on narrow seams and poorly constrained fits.
        if sv[-1] > .02 * sv[0] and np.hypot(*fit[:2]) < .22:
            result[i] -= fit[0]*tangent[i] + fit[1]*bitangent[i]
    return result / np.linalg.norm(result, axis=1)[:, None]


def build(source, folder):
    points, faces = simplify(source / SOURCE)
    ids = controls(points, faces)
    normals = igl.per_vertex_normals(points, faces,
        igl.PerVertexNormalsWeightingType.PER_VERTEX_NORMALS_WEIGHTING_TYPE_ANGLE)
    shell = faces[ids == 127]
    border = np.intersect1d(shell, faces[ids != 127])
    normals[border] = igl.per_vertex_normals(points, shell)[border]
    # Tiny slivers along the smooth shoulder buttons can turn the angle
    # normal inward. Weight these faces by area before computing shadows.
    shoulders = faces[np.isin(ids, [4, 5, 22, 23])]
    buttons = np.unique(shoulders)
    normals[buttons] = igl.per_vertex_normals(points, shoulders)[buttons]
    shade = igl.ambient_occlusion(points, faces, points + .025 * normals, normals, 96)
    # Limit shadow smearing from tiny recesses across the large flat face.
    front = np.unique(shell)
    front = front[points[front, 1] > -15]
    shade[front] = np.minimum(shade[front], .16)
    # The CAD has deep blind screw holes. Preserve the dark recesses
    # where the back photo has no line of sight to the walls.
    x, depth, y = points.T
    for lateral, height in [(21, 11), (61, 31.5), (66.5, 88.75), (0, 76.3)]:
        holes = (np.hypot(abs(x) - lateral, y - height) < 2.21) & (depth < -18)
        shade[holes] = 1.
    surface, faces, ids = zones(np.column_stack([points, normals, shade]), faces, ids)
    surface, faces, ids = sockets(surface, faces, ids)
    surface = surface[:, [0, 2, 1, 3, 5, 4, 6]].copy()
    surface[:, :3] -= [0, 49.6, -24]
    surface, faces, ids = hardware(surface, faces, ids)
    vertices, normals, shade = surface[:, :3], surface[:, 3:6], surface[:, 6]
    normals /= np.linalg.norm(normals, axis=1)[:, None]
    shoulders = np.unique(faces[np.isin(ids, [4, 5, 22, 23, 24, 25])])
    normals[shoulders] = shoulder_normals(vertices[shoulders], normals[shoulders])
    normals = np.rint(normals * 127)
    if len(vertices) >= 65536 or len(faces) > 100000 or not np.isfinite(surface).all():
        raise ValueError("Invalid vertex data")
    result = bytearray(struct.pack("<8sII", b"PRMESH02", len(vertices), len(faces)))
    for pos, normal, occlusion in zip(vertices, normals, shade):
        result.extend(struct.pack("<3f3bB", *pos, *normal.astype(int), round(255*(1-occlusion))))
    for face, tag in zip(faces, ids):
        result.extend(struct.pack("<HHHB", *face, tag))
    result.extend(markings())
    folder.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source / "license.txt", folder / "license.txt")
    (folder / "CREDITS.txt").write_text(CREDIT, encoding="utf-8")
    (folder / "controller.mesh").write_bytes(result)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="Valve folder containing the STL and license.txt")
    parser.add_argument("app", type=Path, help="Folder containing PadRelay's desktop executable")
    args = parser.parse_args()
    build(args.source, args.app / "controller-3d")
