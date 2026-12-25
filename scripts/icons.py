#!/usr/bin/env python3
import argparse
import collections
import gzip
import json
import pathlib
import re
import sys
import xml.etree.ElementTree as ElementTree

LEFT_OUT_LOGOS = {
    "bluetooth": "the Bluetooth SIG logo",
    "bluetooth-connected": "the Bluetooth SIG logo",
    "bluetooth-off": "the Bluetooth SIG logo",
    "bluetooth-searching": "the Bluetooth SIG logo",
    "creative-commons": "the Creative Commons logo",
}
NAME = re.compile(r"[a-z0-9]+(-[a-z0-9]+)*")
PATH_DATA = re.compile(r"[MmZzLlHhVvCcSsQqTtAa0-9 ,.-]+")
FIRST_POINT = re.compile(r"[Mm]\s*(-?[0-9]*\.?[0-9]+)[ ,]*(-?[0-9]*\.?[0-9]+)\s*(.*)", re.DOTALL)
SVG_TAG = "{http://www.w3.org/2000/svg}"


def number(value):
    text = ("%.3f" % float(value)).rstrip("0").rstrip(".")
    return "0" if text == "-0" else text


def words(command, *values):
    return command + " ".join(number(value) for value in values)


def ellipse(cx, cy, rx, ry):
    half = " ".join(number(value) for value in (rx, ry)) + " 0 1 1 0 "
    return words("M", cx, cy - ry) + "a" + half + number(2 * ry) + "a" + half + number(-2 * ry) + "z"


def rectangle(x, y, width, height, rx, ry):
    if rx == 0 or ry == 0:
        return words("M", x, y) + words("h", width) + words("v", height) + words("h", -width) + "z"

    def corner(dx, dy):
        return "a" + " ".join(number(value) for value in (rx, ry)) + " 0 0 1 " + number(dx) + " " + number(dy)

    across, down = width - 2 * rx, height - 2 * ry
    return "".join([
        words("M", x + rx, y), words("h", across), corner(rx, ry), words("v", down), corner(-rx, ry),
        words("h", -across), corner(-rx, -ry), words("v", -down), corner(rx, -ry), "z",
    ])


def absolute_start(data):
    x, y, rest = FIRST_POINT.fullmatch(data.strip()).groups()
    implicit_line = "l" if data.strip()[0] == "m" else "L"
    separator = implicit_line if rest and not rest[0].isalpha() else ""
    return "M" + x + " " + y + separator + rest.lstrip(",")


def element_path(tag, attributes):
    given = dict(attributes)

    def take(name, default=None):
        value = given.pop(name, default)
        return None if value is None else float(value)

    if tag == "path":
        data = absolute_start(given.pop("d"))
    elif tag == "circle":
        radius = take("r")
        data = ellipse(take("cx"), take("cy"), radius, radius)
    elif tag == "ellipse":
        data = ellipse(take("cx"), take("cy"), take("rx"), take("ry"))
    elif tag == "rect":
        x, y, width, height = take("x"), take("y"), take("width"), take("height")
        rx, ry = take("rx"), take("ry")
        rx, ry = (rx if rx is not None else ry or 0), (ry if ry is not None else rx or 0)
        data = rectangle(x, y, width, height, min(rx, width / 2), min(ry, height / 2))
    elif tag == "line":
        data = words("M", take("x1"), take("y1")) + words("L", take("x2"), take("y2"))
    elif tag in ("polyline", "polygon"):
        data = "M" + " ".join(given.pop("points").replace(",", " ").split()) + ("z" if tag == "polygon" else "")
    else:
        raise ValueError("unknown element <%s>" % tag)
    if given or not PATH_DATA.fullmatch(data):
        raise ValueError("<%s> has something unknown: %r %r" % (tag, given, data))
    return data


def dot(tag, attributes):
    if tag != "circle" or attributes["fill"] != "currentColor" or set(attributes) != {"cx", "cy", "r", "fill"}:
        raise ValueError("a filled element is not a plain dot: <%s> %r" % (tag, attributes))
    return ",".join(number(attributes[name]) for name in ("cx", "cy", "r"))


def geometry(elements):
    return json.dumps(elements, sort_keys=True)


def elements_of_svg(file):
    root = ElementTree.parse(file).getroot()
    return [[child.tag.removeprefix(SVG_TAG), dict(child.attrib)] for child in root]


def aliases_by_name(package, nodes):
    by_geometry = {}
    for name in sorted(nodes):
        by_geometry.setdefault(geometry(nodes[name]), name)
    aliases = collections.defaultdict(list)
    for file in sorted((package / "icons").glob("*.svg")):
        if file.stem not in nodes:
            aliases[by_geometry[geometry(elements_of_svg(file))]].append(file.stem)
    return aliases


def line_of(names, elements):
    if not all(NAME.fullmatch(name) for name in names):
        raise ValueError("unexpected name in %r" % names)
    paths = [element_path(tag, attributes) for tag, attributes in elements if "fill" not in attributes]
    dots = [dot(tag, attributes) for tag, attributes in elements if "fill" in attributes]
    return "\t".join([",".join(names), "".join(paths), " ".join(dots)])


def main():
    parser = argparse.ArgumentParser(
        description="Writes crates/supermotion/assets/icons.tsv.gz from an unpacked lucide-static package."
    )
    parser.add_argument("package", type=pathlib.Path, help="the directory that holds icon-nodes.json and icons/")
    parser.add_argument("output", type=pathlib.Path, help="crates/supermotion/assets/icons.tsv.gz")
    arguments = parser.parse_args()
    nodes = json.loads((arguments.package / "icon-nodes.json").read_text(encoding="utf-8"))
    aliases = aliases_by_name(arguments.package, nodes)
    kept = [name for name in sorted(nodes) if name not in LEFT_OUT_LOGOS]
    lines = [line_of([name] + aliases[name], nodes[name]) for name in kept]
    text = "".join(line + "\n" for line in lines).encode("ascii")
    packed = gzip.compress(text, 9, mtime=0)
    arguments.output.write_bytes(packed)
    sys.stderr.write("icons %d, aliases %d, left out %d, text %d bytes, packed %d bytes\n" % (
        len(kept), sum(len(aliases[name]) for name in kept), len(nodes) - len(kept), len(text), len(packed)))


if __name__ == "__main__":
    main()
