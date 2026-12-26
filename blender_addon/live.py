"""Live link to the running Planet Gen app.

The app listens on this computer and makes new maps whenever its planet changes.
This module connects to it, puts the planet and its clouds in the scene, and
swaps in every new set of maps. `src/bridge.rs` is the other end.

Blender's Python does not support background threads, so a timer looks for
messages. The maps are packed into the .blend file: the planet stays as it was
last seen when the app is closed.
"""

import json
import math
import os
import socket
import sys
import time

import bpy
from bpy.app.handlers import persistent

from . import cloud_bridge

PROTOCOL = 1
SIZES = (
    ("1024", "1K", "Quick maps, 2048 x 1024"),
    ("2048", "2K", "4096 x 2048"),
    ("4096", "4K", "8192 x 4096. Takes much longer after every change"),
)
IMAGE_PREFIX = "PlanetGen Live "
# Added to the name of a map that was replaced.
SPENT = " (old)"
COLLECTION = "Planet Gen Live"
PLANET = "Planet Gen Planet"
CLOUDS = "Planet Gen Clouds"
MATERIAL = "Planet Gen Live Surface"
BUMP_NODE = "Planet Gen Relief"
SEA_NODE = "Planet Gen Sea Level"
# Clouds stand this far out, in planet radii: high enough to clear the ground of
# a sphere mesh.
CLOUD_SHELL = 1.004
SURFACE_MAPS = (
    ("albedo.png", "sRGB"),
    ("roughness.png", "Non-Color"),
    ("height.exr", "Non-Color"),
    ("emission.exr", "Non-Color"),
)
KM_PER_HEIGHT_UNIT = 5.0
POLL_SECONDS = 0.1
GREETING_SECONDS = 5.0


def address_path():
    """Where the app leaves its port and key; `user_folder` in src/bridge.rs."""
    if sys.platform == "win32":
        base = os.environ.get("LOCALAPPDATA", "")
    else:
        base = os.path.join(os.path.expanduser("~"), ".cache")
    return os.path.join(base, "planet-gen", "blender-link.json")


class Link:
    """One connection to the app."""

    def __init__(self, size):
        try:
            with open(address_path(), encoding="utf-8") as file:
                address = json.load(file)
            self.socket = socket.create_connection(("127.0.0.1", address["port"]), timeout=1.0)
        except (OSError, ValueError, KeyError) as error:
            raise ConnectionError("Start the Planet Gen app first (newer than 0.7)") from error
        self.socket.setblocking(False)
        self.received = b""
        self.outgoing = b""
        self.since = time.monotonic()
        self.welcome = False
        self.busy = False
        self.size = size
        self.maps = None
        self.send({"key": address["key"], "size": size})

    def send(self, message):
        self.outgoing += json.dumps(message).encode() + b"\n"
        self.flush()

    def flush(self):
        try:
            while self.outgoing:
                sent = self.socket.send(self.outgoing)
                self.outgoing = self.outgoing[sent:]
        except BlockingIOError:
            pass

    def messages(self):
        """Every message that has arrived. Raises ConnectionError at the end."""
        self.flush()
        try:
            while True:
                data = self.socket.recv(65536)
                if not data:
                    raise ConnectionError("Planet Gen was closed")
                self.received += data
        except BlockingIOError:
            pass
        *lines, self.received = self.received.split(b"\n")
        return [json.loads(line) for line in lines]

    def close(self):
        self.socket.close()


_link = None
_status = "Not connected"


def status():
    return _status


def is_connected():
    return _link is not None


def _set_status(text):
    global _status
    if text == _status:
        return
    _status = text
    for manager in bpy.data.window_managers:
        for window in manager.windows:
            for area in window.screen.areas:
                if area.type == "VIEW_3D":
                    area.tag_redraw()


def connect(size):
    """Connects to the app. Raises ConnectionError with a reason to show."""
    global _link
    disconnect()
    _link = Link(size)
    _set_status("Connecting")
    if not bpy.app.timers.is_registered(poll):
        bpy.app.timers.register(poll, first_interval=POLL_SECONDS, persistent=True)


def disconnect(reason="Not connected"):
    global _link
    if _link is not None:
        _link.close()
        _link = None
    _set_status(reason)


def set_size(size):
    if _link is not None and _link.size != size:
        _link.size = size
        _link.send({"size": size})


def _rendering():
    return bpy.app.is_job_running("RENDER") or bpy.app.is_job_running("OBJECT_BAKE")


def poll():
    """Handles what the app sent. Runs on Blender's timer until disconnected."""
    if _link is None:
        return None
    try:
        busy = _rendering()
        if busy != _link.busy:
            _link.busy = busy
            _link.send({"busy": busy})
        for message in _link.messages():
            _handle(message)
        if not _link.welcome and time.monotonic() - _link.since > GREETING_SECONDS:
            raise ConnectionError("Planet Gen does not answer. Is another Blender connected to it?")
        # A render reads the images, so they have to wait for its end.
        if _link.maps is not None and not busy:
            maps, _link.maps = _link.maps, None
            show(maps)
            _set_status("Up to date (took {:.1f} s)".format(maps["seconds"]))
    except (OSError, ValueError) as error:
        disconnect(str(error))
        return None
    except RuntimeError as error:
        # Blender could not read a map; the next change brings new ones.
        _set_status("Could not load the maps: {}".format(error))
    return POLL_SECONDS


def _handle(message):
    if "welcome" in message:
        if message["welcome"]["protocol"] != PROTOCOL:
            raise ConnectionError("This add-on and the Planet Gen app are of different versions")
        _link.welcome = True
        _set_status("Waiting for the planet")
    elif "working" in message:
        _set_status("Updating: {}".format(message["working"]["step"]))
    elif "maps" in message:
        _link.maps = message["maps"]
    elif "failed" in message:
        _set_status("No new maps: {}".format(message["failed"]["reason"]))


# ============ Scene ============

def _swap(path, name, colorspace):
    """Puts the file at `path` in place of the image `name`, in every material
    that uses it, and packs it, since the app deletes the file later.

    The image is a new one each time: a Cycles viewport goes on showing the old
    pixels of an image that is loaded again. It knows images by their address in
    memory, so the old one stays, unused, until the next swap: a new image at the
    address of one just removed would be taken for it. Blender does not save it."""
    spent = [image for image in bpy.data.images if image.name.startswith(name + SPENT)]
    image = bpy.data.images.load(path)
    image.colorspace_settings.name = colorspace
    image.pack()
    old = bpy.data.images.get(name)
    if old is not None:
        old.user_remap(image)
        old.use_fake_user = False
        old.buffers_free()
        old.name = name + SPENT
    image.name = name
    for unused in spent:
        bpy.data.images.remove(unused)
    return image


def _sphere(name, radius, segments=256, rings=128):
    """A smooth sphere mesh, about 20 times faster than bmesh makes one."""
    points = [(0.0, 0.0, radius)]
    for ring in range(1, rings):
        z = radius * math.cos(math.pi * ring / rings)
        flat = radius * math.sin(math.pi * ring / rings)
        points += [
            (flat * math.cos(turn), flat * math.sin(turn), z)
            for turn in (math.tau * segment / segments for segment in range(segments))
        ]
    points.append((0.0, 0.0, -radius))
    last = len(points) - 1
    faces = []
    for segment in range(segments):
        after = (segment + 1) % segments
        faces.append((0, 1 + segment, 1 + after))
        for row in range(1, last - segments, segments):
            faces.append((row + segment, row + segments + segment, row + segments + after, row + after))
        faces.append((last - segments + segment, last, last - segments + after))
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(points, [], faces)
    mesh.polygons.foreach_set("use_smooth", [True] * len(faces))
    mesh.update()
    return mesh


def _object(name, radius, material, collection):
    """The object `name`, made at first and only given back later, so that it
    stays where the user moved it and keeps a material they chose."""
    obj = bpy.data.objects.get(name)
    if obj is None:
        mesh = _sphere(name, radius)
        mesh.materials.append(material)
        obj = bpy.data.objects.new(name, mesh)
        collection.objects.link(obj)
    return obj


def _surface_material(images):
    material = bpy.data.materials.new(MATERIAL)
    material.use_nodes = True
    # Kept in the file even while no object uses it.
    material.use_fake_user = True
    tree = material.node_tree
    tree.nodes.clear()
    coords = tree.nodes.new("ShaderNodeTexCoord")
    coords.location = (-1300, 0)
    uv = tree.nodes.new("ShaderNodeGroup")
    uv.node_tree = cloud_bridge.equirect_group()
    uv.location = (-1100, 0)
    tree.links.new(coords.outputs["Object"], uv.inputs["Vector"])
    textures = {}
    for row, (filename, _) in enumerate(SURFACE_MAPS):
        texture = tree.nodes.new("ShaderNodeTexImage")
        texture.image = images[filename]
        texture.interpolation = "Cubic"
        texture.location = (-850, 450 - row * 300)
        tree.links.new(uv.outputs["UV"], texture.inputs["Vector"])
        textures[filename] = texture.outputs["Color"]
    # The height map holds the sea floor; light falls on the water above it.
    sea = tree.nodes.new("ShaderNodeMath")
    sea.name = SEA_NODE
    sea.operation = "MAXIMUM"
    sea.location = (-500, -150)
    tree.links.new(textures["height.exr"], sea.inputs[0])
    bump = tree.nodes.new("ShaderNodeBump")
    bump.name = BUMP_NODE
    bump.location = (-300, -150)
    tree.links.new(sea.outputs[0], bump.inputs["Height"])
    bsdf = tree.nodes.new("ShaderNodeBsdfPrincipled")
    tree.links.new(textures["albedo.png"], bsdf.inputs["Base Color"])
    tree.links.new(textures["roughness.png"], bsdf.inputs["Roughness"])
    tree.links.new(textures["emission.exr"], bsdf.inputs["Emission Color"])
    bsdf.inputs["Emission Strength"].default_value = 1.0
    tree.links.new(bump.outputs["Normal"], bsdf.inputs["Normal"])
    output = tree.nodes.new("ShaderNodeOutputMaterial")
    output.location = (300, 0)
    tree.links.new(bsdf.outputs[0], output.inputs["Surface"])
    return material


def _show_clouds(folder, planet, collection, has_clouds):
    """Puts the cloud maps on the shell, or hides it on a planet without clouds."""
    shell = bpy.data.objects.get(CLOUDS)
    if has_clouds:
        images = {
            filename: _swap(os.path.join(folder, filename), IMAGE_PREFIX + filename, "Non-Color")
            for filename in (cloud_bridge.DENSITY_FILE, cloud_bridge.DRIVER_FILES["wind"])
        }
        material = cloud_bridge.live_material(
            images[cloud_bridge.DENSITY_FILE], {"wind": images[cloud_bridge.DRIVER_FILES["wind"]]}
        )
        if shell is None:
            shell = _object(CLOUDS, CLOUD_SHELL, material, collection)
            # Moving or turning the planet takes its clouds along.
            shell.parent = planet
    # Only on a change, so that a shell the user has hidden stays hidden.
    if shell is not None and shell.get("planetgen_clouds", True) != has_clouds:
        shell.hide_viewport = shell.hide_render = not has_clouds
    if shell is not None:
        shell["planetgen_clouds"] = has_clouds


def show(maps):
    """Puts a set of maps on the live planet, which is made at first."""
    folder = maps["folder"]
    images = {
        filename: _swap(os.path.join(folder, filename), IMAGE_PREFIX + filename, colorspace)
        for filename, colorspace in SURFACE_MAPS
    }
    scene = bpy.context.scene
    collection = bpy.data.collections.get(COLLECTION)
    if collection is None:
        collection = bpy.data.collections.new(COLLECTION)
        scene.collection.children.link(collection)

    material = bpy.data.materials.get(MATERIAL) or _surface_material(images)
    nodes = material.node_tree.nodes
    # The user may have taken these out of the material.
    if SEA_NODE in nodes:
        nodes[SEA_NODE].inputs[1].default_value = maps["sea_level"]
    if BUMP_NODE in nodes:
        nodes[BUMP_NODE].inputs["Distance"].default_value = KM_PER_HEIGHT_UNIT / maps["radius_km"]
    planet = _object(PLANET, 1.0, material, collection)

    _show_clouds(folder, planet, collection, maps["clouds"])
    # The settings travel in the file, so that this planet can be opened again.
    planet["planetgen_planet"] = json.dumps(maps["planet"])


@persistent
def _file_opened(*_):
    # The new file may hold another planet, which must not change by itself.
    disconnect()


def register():
    bpy.app.handlers.load_post.append(_file_opened)


def unregister():
    disconnect()
    if bpy.app.timers.is_registered(poll):
        bpy.app.timers.unregister(poll)
    if _file_opened in bpy.app.handlers.load_post:
        bpy.app.handlers.load_post.remove(_file_opened)
