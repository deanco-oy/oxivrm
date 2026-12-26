"""Makes a small furnished room, a mug and a hat as .glb files, for trying out scenes and props.

    python3 make_room.py some/folder

Needs nothing but Python. The room is made for this project, so the files have the same license as oxivrm.
"""

import json
import math
import struct
import sys
from pathlib import Path


def sub(a, b):
    return tuple(x - y for x, y in zip(a, b))


def unit(v):
    length = math.sqrt(sum(x * x for x in v)) or 1.0
    return tuple(x / length for x in v)


class File:
    def __init__(self):
        self.materials, self.names, self.nodes, self.spins = [], {}, [], []

    def paint(self, name, color, rough=0.8, metal=0.0, glow=0.0, alpha=1.0):
        """Colors are written as on screen, such as "c98f5a"."""
        r, g, b = (int(color[i : i + 2], 16) / 255 for i in (0, 2, 4))
        linear = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in (r, g, b)]
        material = {
            "name": name,
            "pbrMetallicRoughness": {"baseColorFactor": linear + [alpha], "metallicFactor": metal, "roughnessFactor": rough},
        }
        if glow:
            material["emissiveFactor"] = linear
            material["extensions"] = {"KHR_materials_emissive_strength": {"emissiveStrength": glow}}
        if alpha < 1:
            material["alphaMode"] = "BLEND"
        self.names[name] = len(self.materials)
        self.materials.append(material)

    def node(self, name, place=(0, 0, 0), turn=0.0):
        """Parts that belong together, and move together."""
        node = {"name": name, "place": place, "turn": turn, "parts": {}}
        self.nodes.append(node)
        return Shape(self, node["parts"])

    def spin(self, name, seconds):
        """Lets the last node turn around its Z axis, as an animation of the file."""
        self.spins.append((name, len(self.nodes) - 1, seconds))

    def save(self, path):
        data, views, accessors, meshes, nodes = bytearray(), [], [], [], []

        def store(values, kind, code, size, limits=False):
            flat = [v for value in values for v in value]
            views.append({"buffer": 0, "byteOffset": len(data), "byteLength": len(flat) * 4})
            data.extend(struct.pack(f"<{len(flat)}{code}", *flat))
            accessor = {"bufferView": len(views) - 1, "componentType": 5126 if code == "f" else 5125, "count": len(values), "type": kind}
            if limits:
                accessor["min"] = [min(v[i] for v in values) for i in range(size)]
                accessor["max"] = [max(v[i] for v in values) for i in range(size)]
            accessors.append(accessor)
            return len(accessors) - 1

        for node in self.nodes:
            primitives = []
            for paint, (points, normals, indices) in node["parts"].items():
                attributes = {"POSITION": store(points, "VEC3", "f", 3, True), "NORMAL": store(normals, "VEC3", "f", 3)}
                primitives.append({"attributes": attributes, "indices": store([(i,) for i in indices], "SCALAR", "I", 1), "material": self.names[paint]})
            half = math.radians(node["turn"]) / 2
            nodes.append({"name": node["name"], "mesh": len(meshes), "translation": node["place"], "rotation": [0, math.sin(half), 0, math.cos(half)]})
            meshes.append({"name": node["name"], "primitives": primitives})
        animations = []
        for name, node, seconds in self.spins:
            turns = [(0, 0, math.sin(i * math.pi / 4), math.cos(i * math.pi / 4)) for i in range(5)]
            sampler = {"input": store([(i * seconds / 4,) for i in range(5)], "SCALAR", "f", 1, True), "output": store(turns, "VEC4", "f", 4)}
            animations.append({"name": name, "samplers": [sampler], "channels": [{"sampler": 0, "target": {"node": node, "path": "rotation"}}]})
        text = {
            "asset": {"version": "2.0", "generator": "oxivrm make_room.py"},
            "extensionsUsed": ["KHR_materials_emissive_strength"],
            "scene": 0,
            "scenes": [{"nodes": list(range(len(nodes)))}],
            "nodes": nodes,
            "meshes": meshes,
            "materials": self.materials,
            "accessors": accessors,
            "bufferViews": views,
            "buffers": [{"byteLength": len(data)}],
        }
        if animations:
            text["animations"] = animations
        text = json.dumps(text, separators=(",", ":")).encode()
        text += b" " * (-len(text) % 4)
        size = 28 + len(text) + len(data)
        head = struct.pack("<4sIIII", b"glTF", 2, size, len(text), 0x4E4F534A)
        Path(path).write_bytes(head + text + struct.pack("<II", len(data), 0x004E4942) + data)


class Shape:
    def __init__(self, file, parts):
        self.file, self.parts = file, parts

    def add(self, paint, points, normals, indices):
        assert paint in self.file.names, paint
        to = self.parts.setdefault(paint, ([], [], []))
        first = len(to[0])
        to[0].extend(points)
        to[1].extend(normals)
        to[2].extend(i + first for i in indices)

    def box(self, paint, low, high, round=0.0, steps=3):
        """A box between two corners, with rounded edges."""
        half = [(h - l) / 2 for l, h in zip(low, high)]
        middle = [(h + l) / 2 for l, h in zip(low, high)]
        round = min(round, *half)
        inner = [h - round for h in half]
        # Along each edge of a side: how far the surface leans outward, and which corner is near.
        lean = [math.tan(i / steps * math.pi / 4) for i in range(steps + 1)] if round else [0]
        line = [(-a, -1) for a in reversed(lean)] + [(a, 1) for a in lean]
        for axis in range(3):
            u, v = (axis + 1) % 3, (axis + 2) % 3
            for side in (1, -1):
                points, normals, indices = [], [], []
                for av, sv in line:
                    for au, su in line:
                        direction = [0.0] * 3
                        direction[axis], direction[u], direction[v] = side, au, av
                        normal = unit(direction)
                        point = [0.0] * 3
                        point[axis] = side * inner[axis]
                        point[u], point[v] = su * inner[u], sv * inner[v]
                        points.append(tuple(m + p + n * round for m, p, n in zip(middle, point, normal)))
                        normals.append(normal)
                n = len(line)
                for j in range(n - 1):
                    for i in range(n - 1):
                        a, b, c, d = j * n + i, j * n + i + 1, (j + 1) * n + i + 1, (j + 1) * n + i
                        indices += [a, b, c, a, c, d] if side > 0 else [a, c, b, a, d, c]
                self.add(paint, points, normals, indices)

    def lathe(self, paint, outline, place=(0, 0, 0), steps=32, smooth=False):
        """Turns an outline of (radius, height) points, from bottom to top, around an upright axis."""
        x, y, z = place
        lines = [outline[i : i + 2] for i in range(len(outline) - 1)]
        slopes = [unit((b[1] - a[1], a[0] - b[0])) for a, b in lines]
        for k, (a, b) in enumerate(lines):
            ends = [slopes[k], slopes[k]]
            if smooth and k > 0:
                ends[0] = unit((slopes[k][0] + slopes[k - 1][0], slopes[k][1] + slopes[k - 1][1]))
            if smooth and k + 1 < len(lines):
                ends[1] = unit((slopes[k][0] + slopes[k + 1][0], slopes[k][1] + slopes[k + 1][1]))
            points, normals, indices = [], [], []
            for i in range(steps + 1):
                c, s = math.cos(i * math.tau / steps), math.sin(i * math.tau / steps)
                for (radius, height), (out, up) in zip((a, b), ends):
                    points.append((x + radius * c, y + height, z + radius * s))
                    normals.append((out * c, up, out * s))
                if i < steps:
                    j = i * 2
                    indices += [j, j + 1, j + 3, j, j + 3, j + 2]
            self.add(paint, points, normals, indices)

    def ball(self, paint, radius, place, squash=1.0):
        turn = [math.pi * (i / 12 - 0.5) for i in range(13)]
        self.lathe(paint, [(radius * math.cos(t), radius * squash * math.sin(t)) for t in turn], place, 24, True)

    def ring(self, paint, radius, thick, place, angles=(0, 360)):
        """An upright ring around the Z axis, such as the handle of a mug."""
        points, normals, indices, m = [], [], [], 10
        n = 20
        for i in range(n + 1):
            a = math.radians(angles[0] + (angles[1] - angles[0]) * i / n)
            for j in range(m + 1):
                b = j * math.tau / m
                normal = (math.cos(a) * math.cos(b), math.sin(a) * math.cos(b), math.sin(b))
                points.append(tuple(p + q * radius + k * thick for p, q, k in zip(place, (math.cos(a), math.sin(a), 0), normal)))
                normals.append(normal)
                if i < n and j < m:
                    p, q = i * (m + 1) + j, (i + 1) * (m + 1) + j
                    indices += [p, q, q + 1, p, q + 1, p + 1]
        self.add(paint, points, normals, indices)


    def blade(self, paint, angle, length, width):
        """A flat blade of a fan, tilted, which turns around the Z axis."""
        c, s = math.cos(math.radians(angle)), math.sin(math.radians(angle))
        flat = [(0.012, -0.012, 0.004), (length, -width / 2, 0.012), (length, width / 2, -0.012), (0.012, 0.012, -0.004)]
        points = [(x * c - y * s, x * s + y * c, z) for x, y, z in flat]
        tilt = unit((0, 0.4, 1))
        normal = (-tilt[1] * s, tilt[1] * c, tilt[2])
        self.add(paint, points, [normal] * 4, [0, 1, 2, 0, 2, 3])
        self.add(paint, points, [tuple(-n for n in normal)] * 4, [0, 2, 1, 0, 3, 2])


def room():
    f = File()
    f.paint("wall", "f0e4dc", 0.95)
    f.paint("accent wall", "b9c4e0", 0.95)
    f.paint("wood", "c08a5c", 0.6)
    f.paint("wood 2", "b47f53", 0.6)
    f.paint("pale wood", "e2c39c", 0.6)
    f.paint("white", "f4f2ef", 0.5)
    f.paint("quilt", "e7a7b7", 0.95)
    f.paint("sheet", "fbf3ee", 0.95)
    f.paint("pillow", "b7a5dd", 0.95)
    f.paint("dark", "2b2d38", 0.45)
    f.paint("metal", "c6cad2", 0.3, 0.8)
    f.paint("screen", "6cc3ff", glow=1.6)
    f.paint("pink light", "ff6fb5", glow=2.5)
    f.paint("cyan light", "58f0ff", glow=2.5)
    f.paint("warm light", "ffd9a0", glow=1.8)
    f.paint("mint", "a4d6c4", 0.55)
    f.paint("stone", "d9d6d2", 0.35)
    f.paint("rug", "cbb7e6", 1.0)
    f.paint("rug edge", "f5ecff", 1.0)
    f.paint("leaf", "5da565", 0.8)
    f.paint("clay", "d98a66", 0.9)
    f.paint("sky", "bfe3ff", glow=1.0)
    f.paint("glass", "d8f0ff", 0.05, alpha=0.18)
    for i, color in enumerate(("e2747c", "f0b45e", "6fa8dc", "8bc58b", "9d83cf")):
        f.paint(f"book {i}", color, 0.85)

    # 5.6 m wide and 4 m deep, open to the front and the top. The floor is at 0.
    s = f.node("floor")
    for i in range(20):
        s.box("wood" if i % 3 else "wood 2", (-2.8 + i * 0.28, -0.05, -2), (-2.522 + i * 0.28, 0, 2), 0.003, 1)
    s = f.node("back wall")
    s.box("wall", (-2.8, 0, -2.1), (-0.75, 2.6, -2))
    s.box("wall", (0.55, 0, -2.1), (2.8, 2.6, -2))
    s.box("wall", (-0.75, 0, -2.1), (0.55, 0.95, -2))
    s.box("wall", (-0.75, 2.15, -2.1), (0.55, 2.6, -2))
    s.box("white", (-2.8, 0, -2), (2.8, 0.09, -1.98), 0.005, 1)
    s = f.node("side wall")
    s.box("accent wall", (-2.9, 0, -2.1), (-2.8, 2.6, 2))
    s.box("white", (-2.8, 0, -2), (-2.78, 0.09, 2), 0.005, 1)

    s = f.node("window", (-0.1, 1.55, -2.05))
    for x in (-0.65, -0.03, 0.59):
        s.box("white", (x, -0.6, -0.04), (x + 0.06, 0.6, 0.08), 0.01, 1)
    for y in (-0.6, 0.54):
        s.box("white", (-0.65, y, -0.04), (0.65, y + 0.06, 0.08), 0.01, 1)
    s.box("white", (-0.72, -0.64, 0), (0.72, -0.58, 0.2), 0.01, 1)
    f.node("window glass", (-0.1, 1.55, -2.05)).box("glass", (-0.62, -0.57, 0), (0.62, 0.57, 0.01))
    f.node("sky", (-0.1, 1.55, -2.3)).box("sky", (-1.2, -1, -0.02), (1.2, 1, 0))

    s = f.node("bed", (-1.95, 0, -0.95))
    s.box("pale wood", (-0.8, 0.08, -1.0), (0.62, 0.34, 1.02), 0.03)
    s.box("pale wood", (-0.8, 0.08, -1.05), (0.62, 1.0, -0.97), 0.035)
    s.box("sheet", (-0.76, 0.3, -0.95), (0.58, 0.5, 0.98), 0.07)
    s.box("quilt", (-0.8, 0.34, -0.35), (0.62, 0.56, 1.03), 0.09, 5)
    s.box("sheet", (-0.8, 0.46, -0.42), (0.62, 0.575, -0.2), 0.05)
    s.box("pillow", (-0.68, 0.48, -0.9), (-0.14, 0.66, -0.5), 0.085, 5)
    s.box("pillow", (-0.04, 0.48, -0.9), (0.5, 0.66, -0.5), 0.085, 5)

    s = f.node("rug", (0.05, 0, 0.45))
    s.lathe("rug edge", [(0.95, 0), (0.95, 0.012), (0, 0.012)], steps=64)
    s.lathe("rug", [(0.86, 0.012), (0.86, 0.018), (0, 0.018)], steps=64)

    s = f.node("desk", (0.0, 0, -1.62))
    s.box("pale wood", (-0.75, 0.7, -0.33), (0.75, 0.74, 0.33), 0.012)
    for x in (-0.7, 0.66):
        for z in (-0.28, 0.24):
            s.box("white", (x, 0, z), (x + 0.04, 0.7, z + 0.04), 0.008, 1)
    s = f.node("computer", (0.0, 0.74, -1.62))
    s.box("dark", (-0.36, 0.13, -0.2), (0.3, 0.53, -0.165), 0.012)
    s.box("screen", (-0.345, 0.147, -0.166), (0.285, 0.515, -0.162))
    s.box("dark", (-0.06, 0.02, -0.21), (0.0, 0.2, -0.19), 0.005, 1)
    s.box("dark", (-0.15, 0, -0.26), (0.09, 0.02, -0.1), 0.008, 1)
    s.box("dark", (-0.25, 0, 0.03), (0.17, 0.022, 0.18), 0.008, 1)
    for row in range(4):
        for i in range(12):
            paint = ("white", "pink light", "white", "cyan light")[(i // 3 + row) % 4] if (i + row) % 5 == 0 else "white"
            x, z = -0.237 + i * 0.0335, 0.042 + row * 0.033
            s.box(paint, (x, 0.02, z), (x + 0.028, 0.032, z + 0.027), 0.004, 1)
    s.box("white", (0.235, 0, 0.06), (0.295, 0.03, 0.16), 0.014)
    s.box("dark", (0.42, 0, -0.25), (0.63, 0.44, 0.17), 0.015)
    s.box("glass", (0.632, 0.03, -0.22), (0.634, 0.41, 0.14))
    for y in (0.1, 0.22, 0.34):
        # The fans at the front of the computer.
        s.box("cyan light" if y != 0.22 else "pink light", (0.475, y - 0.045, 0.17), (0.575, y + 0.045, 0.173), 0.0015, 1)

    s = f.node("fan", (-0.57, 0.74, -1.62))
    s.lathe("white", [(0, 0), (0.075, 0), (0.07, 0.015), (0.014, 0.022), (0.012, 0.15)])
    s.box("white", (-0.03, 0.14, -0.07), (0.03, 0.2, 0.0), 0.02)
    s.ring("metal", 0.115, 0.004, (0, 0.17, 0.02))
    s = f.node("fan blades", (-0.57, 0.91, -1.6))
    s.ball("white", 0.02, (0, 0, 0))
    for i in range(4):
        s.blade("mint", i * 90, 0.105, 0.055)
    f.spin("fan", 0.8)

    s = f.node("chair", (0.5, 0, -0.85), 205)
    s.lathe("dark", [(0.03, 0.08), (0.03, 0.42)])
    for i in range(5):
        a = i * math.tau / 5
        s.ball("dark", 0.03, (0.27 * math.cos(a), 0.03, 0.27 * math.sin(a)))
        for k in range(8):
            s.ball("metal", 0.02, (0.035 * k * math.cos(a), 0.085 - 0.003 * k, 0.035 * k * math.sin(a)))
    s.box("white", (-0.25, 0.42, -0.24), (0.25, 0.5, 0.26), 0.04)
    s.box("pillow", (-0.21, 0.48, -0.2), (0.21, 0.53, 0.24), 0.025)
    s.box("white", (-0.22, 0.56, -0.29), (0.22, 1.15, -0.21), 0.04)
    s.box("dark", (-0.03, 0.44, -0.31), (0.03, 0.75, -0.28), 0.01, 1)

    s = f.node("kitchen", (1.95, 0, -1.68))
    s.box("mint", (-0.62, 0.1, -0.3), (0.3, 0.86, 0.27), 0.01, 1)
    s.box("dark", (-0.6, 0, -0.3), (0.3, 0.1, 0.22))
    s.box("stone", (-0.65, 0.86, -0.31), (0.31, 0.9, 0.31), 0.012)
    for x in (-0.6, -0.15):
        s.box("mint", (x, 0.13, 0.27), (x + 0.43, 0.66, 0.29), 0.008, 1)
        s.box("mint", (x, 0.68, 0.27), (x + 0.43, 0.84, 0.29), 0.008, 1)
        s.box("metal", (x + 0.14, 0.75, 0.29), (x + 0.29, 0.765, 0.31), 0.006, 1)
    s.box("dark", (-0.6, 0.9, -0.22), (-0.12, 0.908, 0.22), 0.003, 1)
    for x, z in ((-0.47, -0.1), (-0.25, -0.1), (-0.47, 0.11), (-0.25, 0.11)):
        s.lathe("metal", [(0.08, 0), (0.08, 0.004), (0.065, 0.004)], (x, 0.908, z))
    s.lathe("quilt", [(0, 0), (0.085, 0), (0.09, 0.12), (0.095, 0.125), (0, 0.14)], (-0.25, 0.913, -0.1))
    s.ball("dark", 0.015, (-0.25, 1.063, -0.1))
    s.box("metal", (-0.02, 0.9, -0.17), (0.24, 0.904, 0.16), 0.001, 1)
    s.box("dark", (0.0, 0.904, -0.14), (0.22, 0.906, 0.13))
    s.lathe("metal", [(0.012, 0), (0.012, 0.22)], (0.11, 0.9, -0.21))
    s.box("metal", (0.098, 1.11, -0.215), (0.122, 1.13, -0.03), 0.009, 2)
    s.box("mint", (-0.62, 1.5, -0.3), (0.3, 2.15, 0.02), 0.01, 1)
    for x in (-0.6, -0.15):
        s.box("mint", (x, 1.52, 0.02), (x + 0.43, 2.13, 0.04), 0.008, 1)
        s.box("metal", (x + 0.2, 1.56, 0.04), (x + 0.215, 1.7, 0.06), 0.006, 1)
    s.box("warm light", (-0.55, 1.49, -0.15), (0.22, 1.5, -0.1))
    s = f.node("fridge", (2.52, 0, -1.65))
    s.box("white", (-0.26, 0.04, -0.33), (0.27, 1.72, 0.3), 0.04)
    s.box("white", (-0.25, 0.62, 0.3), (0.26, 1.7, 0.34), 0.02)
    s.box("white", (-0.25, 0.06, 0.3), (0.26, 0.6, 0.34), 0.02)
    s.box("metal", (-0.21, 0.8, 0.34), (-0.19, 1.2, 0.37), 0.009, 1)
    s.box("metal", (-0.21, 0.3, 0.34), (-0.19, 0.5, 0.37), 0.009, 1)

    s = f.node("shelf", (-2.66, 1.5, 0.75))
    s.box("pale wood", (-0.13, -0.03, -0.5), (0.13, 0, 0.5), 0.006, 1)
    z = -0.44
    for i in range(15):
        wide, tall = 0.03 + (i * 7 % 4) * 0.006, 0.19 + (i * 5 % 6) * 0.012
        s.box(f"book {i * 3 % 5}", (-0.1, 0, z), (0.05, tall, z + wide), 0.004, 1)
        z += wide + 0.003
    s.ball("quilt", 0.07, (-0.02, 0.07, 0.3))
    s.ball("quilt", 0.05, (-0.02, 0.17, 0.3))
    for side in (-1, 1):
        s.ball("quilt", 0.02, (-0.02, 0.21, 0.3 + side * 0.035))

    s = f.node("lamp", (-1.1, 0, -1.7))
    s.box("pale wood", (-0.18, 0, -0.18), (0.18, 0.45, 0.18), 0.015)
    s.lathe("white", [(0, 0), (0.06, 0), (0.05, 0.02), (0.012, 0.03), (0.012, 0.2)], (0, 0.45, 0))
    s.lathe("warm light", [(0.12, 0.17), (0.075, 0.34), (0, 0.34)], (0, 0.45, 0))
    s = f.node("plant", (1.05, 0, -1.72))
    s.lathe("clay", [(0, 0), (0.1, 0), (0.14, 0.24), (0.15, 0.24), (0.15, 0.28), (0, 0.27)])
    for i in range(16):
        a, up = i * 2.4, 0.5 + (i * 7 % 10) * 0.05
        for k in range(1, 8):
            t = k / 7
            out = 0.25 * t * t + 0.03 * t
            s.ball("leaf", 0.014 + 0.035 * math.sin(t * math.pi) , (out * math.cos(a), 0.26 + up * t * (1.25 - 0.45 * t), out * math.sin(a)), 0.75)
    return f


def mug():
    """The origin is in the middle, where a hand closes around it."""
    f = File()
    f.paint("glaze", "f7f0e6", 0.25)
    f.paint("stripe", "ef8fa9", 0.25)
    f.paint("coffee", "4b2a1a", 0.15)
    s = f.node("mug")
    s.lathe("glaze", [(0, -0.045), (0.03, -0.045), (0.034, -0.04), (0.036, -0.01)], smooth=False)
    s.lathe("stripe", [(0.036, -0.01), (0.036, 0.015)])
    s.lathe("glaze", [(0.036, 0.015), (0.037, 0.045), (0.035, 0.048), (0.033, 0.045), (0.032, 0.03)])
    s.lathe("coffee", [(0.0325, 0.032), (0, 0.032)])
    s.ring("glaze", 0.022, 0.005, (0.038, 0.0, 0), (-100, 100))
    return f


def hat():
    """The origin is on top of the head. For a head about 0.2 m wide."""
    f = File()
    f.paint("felt", "6d5bb0", 0.95)
    f.paint("ribbon", "ffcf6b", 0.6)
    s = f.node("hat")
    s.lathe("felt", [(0.0, -0.09), (0.2, -0.102), (0.206, -0.096), (0.2, -0.09), (0.112, -0.075)], steps=48, smooth=True)
    s.lathe("ribbon", [(0.113, -0.076), (0.108, -0.04)], steps=48)
    s.lathe("felt", [(0.106, -0.04), (0.09, 0.03), (0.055, 0.12), (0.03, 0.185), (0.012, 0.215), (0, 0.22)], steps=48, smooth=True)
    return f


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    folder = Path(sys.argv[1])
    folder.mkdir(parents=True, exist_ok=True)
    for name, make in (("room", room), ("mug", mug), ("hat", hat)):
        make().save(folder / f"{name}.glb")
