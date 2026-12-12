"""Translate trusted local library GLSL into ZGX shaders at assembly time."""

import json
import re
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
COMPILER = HERE / "build/compiler/debug/lab-wgsl"
UNIFORM = re.compile(r"(?:(/\*\*(?:(?!\*/)[\s\S])*\*/)\s*)?uniform\s+(\w+)\s+(\w+)\s*;")
CHECK = """
struct LayerInput { color:vec4f,p:vec2f,size:vec2f,time:f32,scale:f32,params:array<vec4f,4>,radii:vec4f }
struct FillInput { p:vec2f,size:vec2f,time:f32,scale:f32,params:array<vec4f,4> }
fn zgx_sample(p:vec2f)->vec4f {return vec4f(p,0.,1.);}
fn zgx_backdrop(p:vec2f)->vec4f {return vec4f(p,0.,1.);}
"""


def run(source, *flags):
    p = subprocess.run(
        [COMPILER, *flags], text=True, input=source, check=False, capture_output=True
    )
    if p.returncode:
        raise ValueError(p.stderr[:240])
    return p.stdout


def compile_one(src, row, name):
    shape = row["kind"] == "Shape"
    # The gallery smooths the heated tips and limits the hue excursion.
    if name == "heated-shapes":
        src = src.replace("1.0-abs(x)/len", "1.0-sqrt(x*x+0.0025)/sqrt(len*len+0.0025)")
        src = src.replace(
            "col=palette(col)*u_exposure;",
            """vec3 toned=toHSV(palette(col));
            float hue=toHSV(u_color).x;
            toned.x=hue+clamp(fract(toned.x-hue+0.5)-0.5,-0.045,0.085);
            col=fromHSV(toned)*u_exposure;""",
        )
    if shape:
        # Keep the gallery's antialiased falloff through a stroke centre.
        src = src.replace("glen > 1e-5 ? g / glen : vec2(0.0)", "g / max(glen, 0.52)")
    neighbors = (
        shape and len(re.findall(r"texture(?:2D)?\(\s*u_(?:shape|sdf)\s*,", src)) > 1
    )
    if neighbors:
        src = re.sub(r"textureSize\(u_(?:sdf|shape),\s*0\)", "ivec2(1536,864)", src)
    image = row["kind"] == "Image"
    fields = {}
    samplers = []

    def uniform(m):
        doc, typ, k = m.groups()
        if typ == "sampler2D":
            samplers.append(k)
            return ""
        match = re.search(r"@default\s+([^@*\n]+)", doc or "")
        val = match[1].strip() if match else "0"
        if k not in ("u_resolution", "u_time", "u_mouse"):
            if typ not in ["float", "int", "vec2", "vec3", "vec4"]:
                raise ValueError(typ)
            fields[k] = [typ, val]
        return f"{typ} {k};"

    code = UNIFORM.sub(uniform, src)
    code = re.sub(r"precision\s+\w+\s+\w+\s*;", "", code)
    code = code.replace("gl_FragColor", "labOut").replace("gl_FragCoord", "labCoord")
    prefix = "#version 450\nvec4 labOut;vec4 labCoord;\n"
    for sampler in samplers:
        fn = "labField" if sampler in ("u_shape", "u_sdf") else "labBackdrop"
        code = re.sub(r"texture(?:2D)?\(\s*" + sampler + r"\s*,", fn + "(", code)
        if "vec4 " + fn not in prefix:
            prefix += "vec4 " + fn + "(vec2 uv){return vec4(uv,0.,1.);}\n"
    out = run(prefix + code)
    layer = image or shape
    out = re.sub(r"\blayer\(", "labLayer(", out)
    out = out.replace("fn main(", "fn labRun(")
    out = re.sub(
        r"fn labBackdrop\(.*?\n}",
        """fn labBackdrop(uv:vec2f)->vec4f {
 return zgx_backdrop(clamp(vec2f(uv.x,1.-uv.y),vec2f(0.),vec2f(1.))*labSize);
}""",
        out,
        flags=re.DOTALL,
    )
    out = re.sub(
        r"fn labField\(.*?\n}",
        """fn labField(uv:vec2f)->vec4f { return labMask; }""",
        out,
        flags=re.DOTALL,
    )
    if neighbors:
        # Input coordinates are bottom-up in the library. ZGX samples
        # the retained mask in local, cropped logical pixels.
        out = out.replace(
            "return labMask;",
            """
 let p = (vec2f(uv.x,1.-uv.y)-labCrop.xy)/labCrop.zw;
 let s = zgx_sample(p*labSize);
 return select(vec4f(0.),vec4f(s.r*64.,s.gb*2.-1.,s.a),s.a>0.);
""",
        )
        out += "\nvar<private> labCrop:vec4f;\n"
    out += "\nvar<private> labSize:vec2f;\nvar<private> labMask:vec4f;\n"
    out += (
        "fn layer(ip:LayerInput)->vec4f {\n"
        if layer
        else "fn fill(ip:FillInput)->vec4f {\n"
    )
    out += """labSize=ip.size;
 let uv=ip.p/ip.size;
 let rect=ip.params[1];
 let st=rect.xy+uv*rect.zw;
 labCoord=vec4f(st.x*768.,(1.-st.y)*432.,0.,1.);
"""
    if neighbors:
        out += "labCrop=rect;\n"
    if shape:
        out += """if(ip.color.a<0.001){return vec4f(0.);}
 labMask=vec4f(ip.color.r*64.,ip.color.gb*2.-1.,ip.color.a);
"""
    for key, val in [
        ("u_time", "ip.time*ip.params[0].x+ip.params[0].y"),
        ("u_resolution", "vec2f(768.,432.)"),
        ("u_mouse", "vec2f(384.,216.)"),
    ]:
        if f"var<private> {key}:" in out:
            out += f"{key}={val};\n"
    for k, (typ, _) in fields.items():
        var = k + "_" if k[-1].isdigit() else k
        if f"var<private> {var}:" not in out:
            raise ValueError(k)
        out += f"{var}=LAB_{k};\n"
    out += (
        "labRun();\nreturn vec4f(labOut.rgb,labOut.a*ip.params[0].z"
        + ("*ip.color.a" if shape else "")
        + ");\n}\n"
    )
    probe = out
    for k, (typ, _) in fields.items():
        probe = probe.replace(
            "LAB_" + k + ";",
            ({"float": "0.", "int": "0"}.get(typ, typ + "f(0.)")) + ";",
        )
    run(CHECK + probe, "check")
    return out, fields


def build(root, assets, shaders):
    target = HERE / "build/compiler"
    subprocess.run(
        [
            "cargo",
            "build",
            "--quiet",
            "--locked",
            "-j",
            "4",
            "--manifest-path",
            HERE / "gpu/Cargo.toml",
            "--target-dir",
            target,
        ],
        check=True,
    )
    ids = {}
    work = root / "tab/gpu_src"
    work.mkdir(exist_ok=True)
    for name, row in shaders.items():
        if not row["motion"] or name == "gasfire":
            continue
        if row["kind"] == "Image" and row["inputs"]["text"]:
            continue
        path = next((assets / v for v in row["paths"] if (assets / v).is_file()), None)
        if path is None:
            continue
        try:
            src = path.read_text()
            source, fields = compile_one(src, row, name)
        except ValueError as e:
            print("fallback", name, str(e)[:108])
            continue
        if "]=]" in source:
            continue
        # Compact defaults and preset uniforms. No runtime shader document source.
        key = "soft-shape" if name == "soft-shape-original" else name
        (work / (key + ".luau")).write_text(
            "return {source=[=["
            + source
            + "]=],default="
            + str(row["render"].get("preset") or 0)
            + ",fields="
            + lua(fields)
            + ",presets="
            + lua([x["values"] for x in row["presets"][1:]])
            + "}\n"
        )
        ids[key] = row["kind"]
    (root / "tab/gpu_index.luau").write_text("return " + lua(ids) + "\n")
    print("GPU effects:", len(ids), ", ".join(ids))


def lua(v):
    if isinstance(v, dict):
        return (
            "{"
            + ",".join("[" + json.dumps(k) + "]=" + lua(x) for k, x in v.items())
            + "}"
        )
    if isinstance(v, list):
        return "{" + ",".join(map(lua, v)) + "}"
    return json.dumps(v, ensure_ascii=False)
