# SPDX-FileCopyrightText: 2026 keepvaibin
# SPDX-License-Identifier: GPL-3.0-only

"""make_object.py: writes 02-new-object's model, layers/base/assets/Pinwheel.glb, from numbers.

    python -X utf8 -I tools/make_object.py        (from tests/reference-mods)

A pole on a base, a hub and four blades. The model is skinned to two joints, Root (the pole and the base) and Rotor (the
hub and the blades, at the pole's top), and carries three clips: Spin (slow, looping, the idle one), Whirl (fast,
looping) and Down (the rotor shrinks away once, the clip the kit starts when the object is defeated). Lengths are in
metres (100 game units each); the model faces +Z, so the rotor turns about Z. glTF 2.0 binary, Python's standard
library only; the glTF writing follows the a-new-galaxy example's make_content.py.
"""
import json
import math
import os
import struct

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "02-new-object", "layers", "base", "assets")
HUB_HEIGHT = 1.2


class Gltf:
    def __init__(self):
        self.doc = {"asset": {"version": "2.0", "generator": "make_object.py"}, "scene": 0, "scenes": [{"nodes": []}],
                    "nodes": [], "meshes": [], "materials": [], "accessors": [], "bufferViews": [], "buffers": []}
        self.bin = bytearray()

    def view(self, data, target=None):
        while len(self.bin) % 4:
            self.bin.append(0)
        v = {"buffer": 0, "byteOffset": len(self.bin), "byteLength": len(data)}
        if target:
            v["target"] = target
        self.bin += data
        self.doc["bufferViews"].append(v)
        return len(self.doc["bufferViews"]) - 1

    def accessor(self, values, kind, comp=5126, target=34962, minmax=False):
        width = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}[kind]
        fmt = {5126: "f", 5123: "H", 5125: "I", 5121: "B"}[comp]
        flat = [x for v in values for x in (v if isinstance(v, (list, tuple)) else [v])]
        a = {"bufferView": self.view(struct.pack("<%d%s" % (len(flat), fmt), *flat), target), "componentType": comp,
             "count": len(values), "type": kind}
        if minmax:
            a["min"] = [min(v[i] for v in values) for i in range(width)]
            a["max"] = [max(v[i] for v in values) for i in range(width)]
        self.doc["accessors"].append(a)
        return len(self.doc["accessors"]) - 1

    def material(self, name, color, metallic=0.0, rough=0.5):
        self.doc["materials"].append({"name": name, "pbrMetallicRoughness": {
            "baseColorFactor": color, "metallicFactor": metallic, "roughnessFactor": rough}})
        return len(self.doc["materials"]) - 1

    def node(self, **kw):
        self.doc["nodes"].append(kw)
        return len(self.doc["nodes"]) - 1

    def primitive(self, mesh, material):
        return {"attributes": {"POSITION": self.accessor(mesh.pos, "VEC3", minmax=True),
                               "NORMAL": self.accessor(mesh.nrm, "VEC3"),
                               "TEXCOORD_0": self.accessor(mesh.uv, "VEC2"),
                               "JOINTS_0": self.accessor([[j, 0, 0, 0] for j in mesh.joint], "VEC4", 5121),
                               "WEIGHTS_0": self.accessor([[1.0, 0.0, 0.0, 0.0] for _ in mesh.joint], "VEC4")},
                "indices": self.accessor(mesh.idx, "SCALAR", 5125, 34963), "material": material, "mode": 4}

    def write(self, path):
        while len(self.bin) % 4:
            self.bin.append(0)
        self.doc["buffers"] = [{"byteLength": len(self.bin)}]
        text = json.dumps(self.doc, separators=(",", ":")).encode()
        while len(text) % 4:
            text += b" "
        with open(path, "wb") as f:
            f.write(struct.pack("<III", 0x46546C67, 2, 12 + 8 + len(text) + 8 + len(self.bin)))
            f.write(struct.pack("<II", len(text), 0x4E4F534A) + text)
            f.write(struct.pack("<II", len(self.bin), 0x004E4942) + bytes(self.bin))
        print(path)


class Mesh:
    def __init__(self):
        self.pos, self.nrm, self.uv, self.idx, self.joint = [], [], [], [], []

    def add(self, other, joint):
        base = len(self.pos)
        self.pos += other.pos
        self.nrm += other.nrm
        self.uv += other.uv
        self.idx += [i + base for i in other.idx]
        self.joint += [joint] * len(other.pos)


def box(lo, hi):
    """A box from its lowest to its highest corner, flat normals, faces wound counter-clockwise seen from outside."""
    m = Mesh()
    x0, y0, z0 = lo
    x1, y1, z1 = hi
    faces = [
        ([[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]], [1.0, 0.0, 0.0]),
        ([[x0, y0, z1], [x0, y1, z1], [x0, y1, z0], [x0, y0, z0]], [-1.0, 0.0, 0.0]),
        ([[x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0]], [0.0, 1.0, 0.0]),
        ([[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]], [0.0, -1.0, 0.0]),
        ([[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]], [0.0, 0.0, 1.0]),
        ([[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]], [0.0, 0.0, -1.0]),
    ]
    for corners, normal in faces:
        b = len(m.pos)
        m.pos += corners
        m.nrm += [normal] * 4
        m.uv += [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]
        m.idx += [b, b + 1, b + 2, b, b + 2, b + 3]
    return m


def quat_axis(axis, angle):
    s = math.sin(angle / 2.0)
    return [axis[0] * s, axis[1] * s, axis[2] * s, math.cos(angle / 2.0)]


def frames(n):
    return [k / 60.0 for k in range(n + 1)]


def skinned(g, name, joints, parts, clips, once=()):
    """joints: [(name, parent index or None, local translation)]; parts: [(Mesh, material, joint)];
    clips: {name: {joint: (path, times, values)}}; once: the clips that play once and stay on their last frame."""
    nodes = [g.node(name=jn, translation=list(t)) for jn, parent, t in joints]
    for k, (jn, parent, t) in enumerate(joints):
        if parent is not None:
            g.doc["nodes"][nodes[parent]].setdefault("children", []).append(nodes[k])
    world = []
    for jn, parent, t in joints:
        base = world[parent] if parent is not None else [0.0, 0.0, 0.0]
        world.append([base[i] + t[i] for i in range(3)])
    ibm = [[1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, -w[0], -w[1], -w[2], 1] for w in world]
    g.doc["skins"] = [{"joints": nodes, "skeleton": nodes[0],
                       "inverseBindMatrices": g.accessor(ibm, "MAT4", target=None)}]
    mesh = {"name": name, "primitives": []}
    for part, material, joint in parts:
        m = Mesh()
        m.add(part, joint)
        # Each part is made about its joint's place; at rest it stands where the joint does.
        m.pos = [[p[i] + world[joint][i] for i in range(3)] for p in m.pos]
        mesh["primitives"].append(g.primitive(m, material))
    g.doc["meshes"].append(mesh)
    body = g.node(name=name, mesh=0, skin=0)
    g.doc["scenes"][0]["nodes"] = [nodes[0], body]
    animations = []
    for clip, tracks in clips.items():
        samplers, channels = [], []
        for joint, (path, times, values) in tracks.items():
            kind = "VEC4" if path == "rotation" else "VEC3"
            a_in = g.accessor(times, "SCALAR", target=None)
            g.doc["accessors"][a_in]["min"], g.doc["accessors"][a_in]["max"] = [min(times)], [max(times)]
            samplers.append({"input": a_in, "output": g.accessor(values, kind, target=None),
                             "interpolation": "LINEAR"})
            channels.append({"sampler": len(samplers) - 1, "target": {"node": nodes[joint], "path": path}})
        a = {"name": clip, "samplers": samplers, "channels": channels}
        if clip in once:
            a["extras"] = {"nebula": {"play": "once"}}
        animations.append(a)
    g.doc["animations"] = animations


def pinwheel():
    g = Gltf()
    pole = g.material("PinwheelPole", [0.62, 0.62, 0.68, 1.0], 0.5, 0.4)
    base = g.material("PinwheelBase", [0.25, 0.27, 0.35, 1.0], 0.2, 0.6)
    hub = g.material("PinwheelHub", [0.98, 0.85, 0.2, 1.0], 0.4, 0.3)
    blades = [g.material("PinwheelBladeRed", [0.9, 0.2, 0.2, 1.0]), g.material("PinwheelBladeBlue", [0.2, 0.4, 0.9, 1.0]),
              g.material("PinwheelBladeGreen", [0.2, 0.75, 0.3, 1.0]), g.material("PinwheelBladeYellow", [0.95, 0.8, 0.2, 1.0])]
    parts = [
        (box([-0.5, 0.0, -0.5], [0.5, 0.1, 0.5]), base, 0),
        (box([-0.05, 0.1, -0.05], [0.05, HUB_HEIGHT, 0.05]), pole, 0),
        (box([-0.12, -0.12, -0.08], [0.12, 0.12, 0.12]), hub, 1),
        (box([0.12, -0.14, -0.02], [1.0, 0.14, 0.02]), blades[0], 1),
        (box([-1.0, -0.14, -0.02], [-0.12, 0.14, 0.02]), blades[1], 1),
        (box([-0.14, 0.12, -0.02], [0.14, 1.0, 0.02]), blades[2], 1),
        (box([-0.14, -1.0, -0.02], [0.14, -0.12, 0.02]), blades[3], 1),
    ]
    spin = {1: ("rotation", frames(120), [quat_axis([0, 0, 1], -2 * math.pi * k / 120) for k in range(121)])}
    whirl = {1: ("rotation", frames(24), [quat_axis([0, 0, 1], -2 * math.pi * k / 24) for k in range(25)])}
    down = {1: ("scale", frames(30), [[1.0 - k / 30.0] * 3 for k in range(31)])}
    skinned(g, "Pinwheel", [("Root", None, (0.0, 0.0, 0.0)), ("Rotor", 0, (0.0, HUB_HEIGHT, 0.0))], parts,
            {"Spin": spin, "Whirl": whirl, "Down": down}, once=("Down",))
    g.write(os.path.join(OUT, "Pinwheel.glb"))


if __name__ == "__main__":
    os.makedirs(OUT, exist_ok=True)
    pinwheel()
