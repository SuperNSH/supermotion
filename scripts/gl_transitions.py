#!/usr/bin/env python3
import argparse
import json
import pathlib
import re
import sys

CHOSEN = [
    "Accordion",
    "ApertureWipe",
    "BokehDissolve",
    "BookFlip",
    "BrushWipe",
    "CircleBurst",
    "ColorPanelWipe",
    "Crumple",
    "CurtainRise",
    "Curtains",
    "CylinderRoll",
    "DirectionalWarp",
    "Disintegrate",
    "Doorway",
    "FlameWipe",
    "FlowDissolve",
    "Globe",
    "GooeyWipe",
    "HeartWipe",
    "Honeycomb",
    "InkBleed",
    "InsideCube",
    "InvertedPageCurl",
    "LightWipe",
    "LiquidFill",
    "PaintDissolve",
    "PaperFold",
    "PaperPlane",
    "PaperTear",
    "PetalGust",
    "Puzzle",
    "Shatter",
    "SketchDissolve",
    "SplitFlap",
    "StarWipe",
    "TvTurnOff",
    "Umbrella",
    "WarpSpeed",
    "WaterDrop",
    "WaveWipe",
    "WhipSpin",
]

LEFT_OUT = {
    "CornerPin": "the last corner snaps into place, which reads as a jump",
    "CrossZoom": "its header names glfx.js as a source and the crate does not carry that project's notice",
    "DreamyZoom": "the whole frame flashes white",
    "Kaleidoscope": "both scenes show through the pattern, which looks muddy",
    "RotateScaleFade": "the scenes are lost in a close-up for the whole transition",
    "SlideProjector": "the frame is a bright blank screen half way",
    "Swap": "it is still far from the incoming scene just before it ends, so it ends with a jump",
}

LICENCES = {"MIT": "MIT", "BSD 2 Clause": "BSD-2-Clause", "BSD 3 Clause": "BSD-3-Clause"}
KINDS = {"Float": "number", "Int": "integer", "Bool": "boolean", "Vec2": "vector", "Vec3": "vector", "Vec4": "vector", "IVec2": "integers"}
MAX_SOURCE_BYTES = 60 * 1024
RESERVED = r"\b(shade|nsh\w*|sample_\w+|sm_\w+|gl_from|gl_to|gl_premultiplied)\b"
ENTRY = re.compile(
    r"fn main_1\(\) \{\n    var (\w+): vec2<f32>;\n\n    let (\w+) = _uv_1;\n    \1 = \2;\n"
    r"    let (\w+) = transition\(\(&\1\)\);\n    _fragColor = \3;\n    return;\n\}\n\n@fragment.*\Z",
    re.S,
)
WGSL_WORDS = {"type", "target"}
NOTICE_HEADING = "## gl-transitions"


class Refused(Exception):
    pass


def catalogue(crate):
    text = (crate / "generated/catalog.rs").read_text(encoding="utf-8")
    entries = {}
    for block in text.split("\n    Transition {\n")[1:]:
        entry = {key: re.search(r'^        %s: "([^"]*)"' % key, block, re.M).group(1) for key in ("name", "author", "license")}
        entry["textures"] = "textures: &[]" not in block
        entry["params"] = [param(part) for part in block.split("            Param {\n")[1:]]
        entries[entry["name"]] = entry
    return entries


def param(block):
    name = re.search(r'name: "(\w+)"', block).group(1)
    kind = re.search(r"ty: ParamType::(\w+)", block).group(1)
    value = re.search(r"default: Value::\w+\((.*)\),\n", block).group(1)
    found = {"kind": "color" if "color: true" in block else KINDS[kind], "value": json.loads(value)}
    for bound in ("min", "max"):
        limit = re.search(r"%s: Some\(([-\d.]+)\)" % bound, block)
        if limit:
            found[bound] = json.loads(limit.group(1))
    return name, found


def original_notice(crate, name):
    text = (crate / "generated/LICENSES.md").read_text(encoding="utf-8")
    section = re.search(r"^## %s$(.*?)(?=^## |\Z)" % name, text, re.M | re.S)
    if not section:
        raise Refused("LICENSES.md has no text for it")
    copyright = re.search(r"/\*\n(Copyright .*?)\*/", section.group(1), re.S)
    if not copyright:
        raise Refused("LICENSES.md has no copyright notice for it")
    return copyright.group(1).split("in vec2 texCoord;")[0].strip()


def converted(wgsl, credits, notice, params):
    header, body = wgsl.split("struct Uniforms {", 1)
    head = [line for line in header.strip().splitlines() if not line.startswith("// Bindings")] + credits
    if notice:
        head += ["/*", notice, "*/"]
    members, body = body.split("\n}\n", 1)
    kept = [line for line in members.strip().splitlines() if not re.match(r"\s*(progress|ratio): f32,", line)]
    body, bindings = re.subn(r"@group\(0\) @binding\(\d\) *\nvar[^;]*;\n", "", body)
    if bindings != 4:
        raise Refused("it binds something other than its uniforms and two scenes")
    body, entries = ENTRY.subn("", body)
    if entries != 1:
        raise Refused("its entry point has another shape")
    body = re.sub(r"var<private> (_fragColor|_uv_1): [^;]*;\n", "", body)
    clash = re.search(RESERVED, body)
    if clash and re.search(r"\b(fn|var<private>|const) %s\b" % clash.group(1), body):
        raise Refused("it defines %s, a name the engine owns" % clash.group(1))
    body = re.sub(r"textureSampleLevel\(_(from|to), _sampler, (.*), 0f\);", r"gl_\1(\2);", body)
    for name in params:
        body = re.sub(r"\buniforms\.%s_\b" % name, "uniforms.%s" % name, body)
        kept = [re.sub(r"\b%s_:" % name, "%s:" % name, line) for line in kept]
    if any(name in WGSL_WORDS for name in params):
        raise Refused("a setting has a name WGSL keeps for itself")
    for name in re.findall(r"^\s*(\w+): vec2<i32>,$", "\n".join(kept), re.M):
        body = re.sub(r"\buniforms\.%s\b" % name, "vec2<i32>(uniforms.%s)" % name, body)
    kept = [line.replace("vec2<i32>", "vec2<f32>") for line in kept]
    body = body.replace("uniforms.progress", "nsh.progress").replace("uniforms.ratio", "(nsh.size.x / nsh.size.y)")
    if re.search(r"\btexture\w+\(|@\w+|\b_from\b|\b_to\b|\b_sampler\b|[`\\]|\$\{", body):
        raise Refused("something of its GL host is left over")
    if kept:
        body = "struct Uniforms {\n%s\n}\n%s" % ("\n".join(kept), body)
    lines = [line.strip() for line in body.splitlines()]
    source = "\n".join(head + [line for line in lines if line]) + "\n"
    if len(source.encode()) > MAX_SOURCE_BYTES:
        raise Refused("it is longer than an NSH shader may be")
    return source


def convert(crate, entries, name):
    if name in LEFT_OUT:
        raise Refused(LEFT_OUT[name])
    entry = entries.get(name)
    if entry is None:
        raise Refused("the crate has no such transition")
    if entry["textures"]:
        raise Refused("it needs a picture of its own")
    licence = LICENCES.get(entry["license"])
    if licence is None:
        raise Refused("its licence is %s" % entry["license"])
    wgsl = (crate / "generated/wgsl" / (name + ".wgsl")).read_text(encoding="utf-8")
    for line in ("Author: " + entry["author"], "License: " + entry["license"], "generated from https://"):
        if line not in wgsl:
            raise Refused("its header does not say %s" % line)
    glsl = (crate / "generated/glsl" / (name + ".glsl")).read_text(encoding="utf-8")
    credits = [line for line in glsl.splitlines() if line.startswith("//") and "http" in line]
    notice = None if licence == "MIT" else original_notice(crate, name)
    return {
        "name": name,
        "author": entry["author"],
        "licence": licence,
        "params": entry["params"],
        "notice": notice,
        "source": converted(wgsl, credits, notice, [param for param, _ in entry["params"]]),
    }


def literal(value):
    if isinstance(value, list):
        return "[%s]" % ", ".join(map(literal, value))
    return "%g" % value if isinstance(value, float) else json.dumps(value)


def module(shaders):
    out = ["export const GL_TRANSITIONS = {"]
    for shader in shaders:
        out.append("  %s: {" % shader["name"])
        out.append("    author: %s," % json.dumps(shader["author"], ensure_ascii=False))
        out.append('    licence: "%s",' % shader["licence"])
        if shader["params"]:
            out.append("    params: {")
            for name, found in shader["params"]:
                fields = ", ".join("%s: %s" % (key, json.dumps(value) if key == "kind" else literal(value)) for key, value in found.items())
                out.append("      %s: { %s }," % (name, fields))
            out.append("    },")
        else:
            out.append("    params: {},")
        out.append("    source: `%s`," % shader["source"])
        out.append("  },")
    out += ["} as const;", ""]
    return "\n".join(out)


def cell(text):
    return re.sub(r"([|<>@_*])", r"\\\1", text)


def notice(crate, shaders):
    licence = (crate / "LICENSE").read_text(encoding="utf-8").split("\nNote: ")[0].strip()
    out = [
        NOTICE_HEADING,
        "",
        "The shaders in `tsx/gl-transitions.ts` come from the gl-transitions 2.1.5 crate",
        "(https://github.com/gl-transitions/gl-transitions). `scripts/gl_transitions.py` converts them: the texture bindings and",
        "the entry point are replaced and the outgoing and incoming scenes are read instead.",
        "",
        "| Transition | Author | Licence |",
        "|---|---|---|",
    ]
    out += ["| %s | %s | %s |" % (shader["name"], cell(shader["author"]), shader["licence"]) for shader in shaders]
    out += ["", "The MIT ones are under this licence:", "", "```", licence, "```", ""]
    for shader in shaders:
        if shader["notice"]:
            out += ["%s is under this licence:" % shader["name"], "", "```", shader["notice"], "```", ""]
    return "\n".join(out)


def main():
    parser = argparse.ArgumentParser(
        description="Writes tsx/gl-transitions.ts and its part of NOTICE.md from the unpacked gl-transitions crate."
    )
    parser.add_argument("crate", type=pathlib.Path, help="the unpacked gl-transitions-2.1.5 folder")
    crate = parser.parse_args().crate
    root = pathlib.Path(__file__).resolve().parent.parent
    entries = catalogue(crate)
    shaders = []
    for name in sorted(CHOSEN):
        try:
            shaders.append(convert(crate, entries, name))
        except Refused as reason:
            sys.exit("%s: %s" % (name, reason))
    (root / "tsx/gl-transitions.ts").write_text(module(shaders), encoding="utf-8")
    path = root / "NOTICE.md"
    before, _, after = path.read_text(encoding="utf-8").partition("\n" + NOTICE_HEADING + "\n")
    rest = after.partition("\n## ")[2]
    text = before.rstrip("\n") + "\n\n" + notice(crate, shaders)
    path.write_text(text + ("\n## " + rest if rest else ""), encoding="utf-8")


if __name__ == "__main__":
    main()
