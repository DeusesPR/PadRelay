"""Drafts use exactly the profile format read by the native Linux mapper."""
import configparser
import io
import os
from pathlib import Path
import subprocess
import tempfile

NAMES = dict(back="View", start="Menu", guide="Steam", quick="Quick",
             lt="L2 full pull", rt="R2 full pull", ls="Left stick click", rs="Right stick click",
             lb="L1", rb="R1", left="D-pad left", right="D-pad right", up="D-pad up", down="D-pad down")
OUTPUTS = "a b x y lb rb lt rt ls rs back start guide up down left right none".split()


def name(key):
    return NAMES.get(key, key.upper() if len(key) <= 2 else
                     key.replace("lpad-", "left-pad-").replace("rpad-", "right-pad-").replace("-", " ").capitalize())


def output(key):
    if key == "none":
        return "Unassigned"
    return "Xbox " + (name(key) if key in ("up", "down", "left", "right") else
                      key.upper() if len(key) <= 2 else key.capitalize())


def atomic(path, content):
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=path.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as stream:
            stream.write(content)
        os.replace(tmp, path)
    finally:
        Path(tmp).unlink(missing_ok=True)


def read(binary, path):
    if path.exists() and (not path.is_file() or path.stat().st_size > 1024 * 1024):
        raise ValueError("Please select a local PadRelay profile under 1 MB.")
    result = subprocess.run([binary, "show", "--profile", path], capture_output=True,
                            text=True, encoding="utf-8", timeout=5)
    if result.returncode or "[general]" not in result.stdout:
        raise ValueError(result.stderr.strip()[:300] or "Could not read this profile.")
    return result.stdout[result.stdout.index("[general]"):]


def parse(text):
    cfg = configparser.ConfigParser(interpolation=None)
    cfg.read_string(text)
    return {key: dict(cfg[key]) for key in cfg.sections()}


def dump(data):
    cfg = configparser.ConfigParser(interpolation=None)
    cfg.read_dict(data)
    buffer = io.StringIO()
    cfg.write(buffer)
    return buffer.getvalue()


class Draft:
    def __init__(self, text, defaults):
        self.data = parse(text)
        self.base = parse(defaults)
        self.saved = dump(self.data)
        self.history = [self.saved]
        self.index = 0
        self.layer = ""

    def record(self):
        text = dump(self.data)
        if text != self.history[self.index]:
            self.history = (self.history[:self.index + 1] + [text])[-40:]
            self.index = len(self.history) - 1

    def undo(self, delta):
        if 0 <= self.index + delta < len(self.history):
            self.index += delta
            self.data = parse(self.history[self.index])
            if self.layer not in self.layers():
                self.layer = ""

    @property
    def dirty(self):
        return self.saved != self.history[self.index]

    def layers(self):
        return [k[4:] for k in self.data if k.startswith("set.") and ".axis." not in k]

    def section(self, key):
        axis = "axis." + key
        if self.layer:
            return "set." + self.layer + ("." + axis if axis in self.data else "")
        return axis if axis in self.data else "buttons"

    def value(self, key):
        axis = "axis." + key
        if axis in self.data:
            return self.data.get(self.section(key), self.data[axis])
        return self.data.get(self.section(key), {}).get(key, self.data["buttons"][key])

    def original(self, key):
        root = self.data if self.layer else self.base
        return root["axis." + key] if "axis." + key in root else root["buttons"][key]

    def assign(self, key, value):
        section = self.section(key)
        if "axis." + key in self.data:
            if self.layer and value is None:
                self.data.pop(section, None)
            else:
                self.data[section] = dict(value or self.original(key))
        elif self.layer and value is None:
            self.data[section].pop(key, None)
        else:
            self.data[section][key] = value or self.original(key)

    def labels(self):
        labels, changed = {}, set()
        for key in [*self.data["buttons"], *(k[5:] for k in self.data if k.startswith("axis."))]:
            value = self.value(key)
            if isinstance(value, str):
                dest, *mode = value.split(",")
                labels[key] = output(dest) + (" · " + mode[0].title() if mode else "")
            else:
                labels[key] = name(value["target"])
            if value != self.original(key):
                changed.add(key)
        for layer in self.layers():
            entry = self.data["set." + layer]
            labels[entry["trigger"]] = ("Toggle " if entry["toggle"] == "true" else "Hold for ") + layer
            changed.add(entry["trigger"])
        return labels, changed
