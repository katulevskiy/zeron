#!/usr/bin/env python3
"""generation_guides.py on a scratch copy of the assembled plugin's guides.

    python3 -B design-lab/tests/generation_guides_test.py

The integration cases need design-lab/build/design-lab (or DESIGN_LAB_PLUGIN)
built without this patch. Luau checks run when luau/luau-compile are on PATH.
Scratch goes to $DEVTMP or ~/Documents/dev/tmp.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
LAB = HERE.parent
sys.path[:0] = [str(LAB)]
import generation_guides as gg  # noqa: E402
from build import patch  # noqa: E402

BUILD = Path(os.environ.get("DESIGN_LAB_PLUGIN") or LAB / "build/design-lab")
SCRATCH = Path(os.environ.get("DEVTMP") or Path.home() / "Documents/dev/tmp")
LUAU, COMPILE = shutil.which("luau"), shutil.which("luau-compile")


VU = "dfd8ab06325f1c3d3d519c20000ceb9eaf103eb4"


def unadapted(plugin):
    """A plugin tree whose packed guides predate generation_guides."""
    catalog = plugin / "catalog.luau"
    if not catalog.is_file():
        return False
    m = re.search(r'id="guide/out-skills-pen-dev-execute".*?body="(b[0-9a-f]+)"', catalog.read_text())
    return bool(m) and 'Generate(type: "stock"' in gg.read_blob(plugin / "engine/pack", m[1])


GUIDES = next((p for p in (BUILD, LAB / "build/check") if unadapted(p)), None)


def core_text():
    """The core guide as build.py leaves it before integrate()."""
    f = BUILD / "engine/guide_text.luau"
    if f.is_file() and "### Without images" in f.read_text():
        return f.read_text()
    try:
        text = subprocess.run(["git", "-C", str(LAB / "build/vu"), "show", f"{VU}:engine/guide_text.luau"],
                              capture_output=True, text=True, check=True).stdout
    except (OSError, subprocess.CalledProcessError):
        return None
    return text.replace("M.CORE = [[", "M.CORE = [[\n" + (LAB / "workflow.md").read_text() + "\n", 1)


CORE = core_text()


def copy_guides(dest):
    """guide_text, catalog and the pack modules guide rows use."""
    (dest / "engine/pack").mkdir(parents=True)
    (dest / "engine/guide_text.luau").write_text(CORE)
    catalog = (GUIDES / "catalog.luau").read_text()
    (dest / "catalog.luau").write_text(catalog)
    for m in gg.ROW.finditer(catalog):
        for f in (GUIDES / "engine/pack").glob(m[2] + "*.luau"):
            shutil.copy(f, dest / "engine/pack" / f.name)


def compiles(path):
    return subprocess.run([COMPILE, "--text", str(path)], capture_output=True, text=True)


class Scratch(unittest.TestCase):
    def setUp(self):
        SCRATCH.mkdir(parents=True, exist_ok=True)
        self.dir = Path(tempfile.mkdtemp(prefix="lab-gen-guides-", dir=SCRATCH))
        self.addCleanup(shutil.rmtree, self.dir, True)


@unittest.skipUnless(GUIDES and CORE, "needs unadapted packed guides (build/check or build/design-lab) and build/vu")
class Integrate(Scratch):
    def setUp(self):
        super().setUp()
        self.root = self.dir / "design-lab"
        copy_guides(self.root)
        self.before = (self.root / "engine/guide_text.luau").read_text()
        gg.integrate(self.root, patch)
        self.core = (self.root / "engine/guide_text.luau").read_text()
        self.catalog = (self.root / "catalog.luau").read_text()
        self.guides = {m[1]: gg.read_blob(self.root / "engine/pack", m[2]) for m in gg.ROW.finditer(self.catalog)}

    def test_core_has_no_contradictions(self):
        self.assertIsNone(gg.INCOMPATIBLE.search(self.core))
        self.assertIn("### Imagery", self.core)
        self.assertNotIn("example.com/photos", self.core)
        self.assertIn('Generate(FindByName("Photo", G.hero),', self.core)

    def test_version_is_derived_and_stable(self):
        old = int(re.search(r"^M\.VERSION = (\d+)$", self.before, re.M)[1])
        new = int(re.search(r"^M\.VERSION = (\d+)$", self.core, re.M)[1])
        self.assertGreater(new, old)
        self.assertIn(f"Guide version {new}.", self.core)
        self.assertEqual(gg.bump_version(self.root), new)  # same content, same version
        f = self.root / "engine/guide_text.luau"
        f.write_text(f.read_text().replace("### Imagery", "### Imagery and art"))
        self.assertNotEqual(gg.bump_version(self.root), new)

    def test_packed_guides(self):
        self.assertEqual(self.guides["guide/out-skills-pen-dev-generate"], gg.adapt("guide/out-skills-pen-dev-generate", gg.GENERATE_MD, "out/skills/pen-dev/generate.md"))
        self.assertIn("design_svg({did, target, expectedVersion, svg})", self.guides["guide/out-skills-pen-dev-generate"])
        self.assertTrue(self.guides["guide/pen-dev"].split("\n---\n", 1)[1].lstrip().startswith("> " + gg.NOTE))
        execute = self.guides["guide/out-skills-pen-dev-execute"]
        self.assertIn('function Generate(nodeId: string, prompt: string, kind: "image" | "svg")', execute)
        self.assertNotIn("get_app_state` lists `Generate`", execute)
        self.assertIn('Generate(heroId, "Wall of paper tickets', self.guides["guide/out-skills-pen-dev-guide-whiteboard-example"])
        self.assertIn('Generate(frameId, prompt, "svg")', self.guides["guide/out-skills-pen-dev-guide-logo"])
        self.assertNotIn("with `get_style`", self.guides["guide/out-skills-pen-dev-new-design"])
        self.assertNotIn("`get_style()` lists", self.guides["guide/pen-dev"])
        for ident, text in self.guides.items():
            self.assertIsNone(gg.INCOMPATIBLE.search(text), ident)
            for target in re.findall(r"\]\((guide/[^)\s]+)\)", text):
                self.assertIn(target, self.guides, f"{ident} links {target}")

    def test_untouched_guides_keep_their_modules(self):
        old = {m[1]: m[2] for m in gg.ROW.finditer((GUIDES / "catalog.luau").read_text())}
        new = {m[1]: m[2] for m in gg.ROW.finditer(self.catalog)}
        self.assertEqual(old.keys(), new.keys())
        self.assertEqual(old["guide/pencil-skills-better-accessibility-license"], new["guide/pencil-skills-better-accessibility-license"])
        self.assertNotEqual(old["guide/pen-dev"], new["guide/pen-dev"])
        rest = self.catalog.replace("\n", "")
        self.assertEqual(rest.count('kind="guide"'), (GUIDES / "catalog.luau").read_text().replace("\n", "").count('kind="guide"'))

    def test_adapt_is_idempotent(self):
        for m in gg.ROW.finditer(self.catalog):
            ident, path = m[1], m[3].strip('"')
            self.assertEqual(gg.adapt(ident, self.guides[ident], path), self.guides[ident], ident)

    @unittest.skipUnless(COMPILE, "luau-compile not on PATH")
    def test_luau_compiles(self):
        r = compiles(self.root / "engine/guide_text.luau")
        self.assertEqual(r.returncode, 0, r.stderr)
        r = compiles(self.root / "catalog.luau")
        self.assertEqual(r.returncode, 0, r.stderr)
        snippets = re.findall(r"```luau\n(.*?)```", self.core + self.guides["guide/out-skills-pen-dev-generate"], re.S)
        landing = [s for s in snippets if "G.page = Insert" in s or "Generate(" in s]
        self.assertGreaterEqual(len(landing), 3)
        for i, s in enumerate(landing):
            f = self.dir / f"snippet{i}.luau"
            f.write_text(s)
            r = compiles(f)
            self.assertEqual(r.returncode, 0, s + r.stderr)

    @unittest.skipUnless(LUAU, "luau not on PATH")
    def test_luau_loads_guides(self):
        probe = self.root / "probe.luau"
        probe.write_text('''local Text = require("./engine/guide_text")
assert(type(Text.VERSION) == "number" and Text.VERSION > 3)
assert(string.find(Text.CORE, "needs_agent", 1, true))
assert(string.find(Text.TOPICS["landing-pages"], "Generate(FindByName", 1, true))
local n = 0
for _, row in require("./catalog") do
    if row.kind == "guide" then
        local body = require("./engine/pack/" .. row.body)
        assert(type(body) == "string" and #body > 0, row.id)
        n += 1
    end
end
print(n)
''')
        r = subprocess.run([LUAU, str(probe)], capture_output=True, text=True, cwd=self.root)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(int(r.stdout.split()[-1]), len(self.guides))


@unittest.skipUnless((BUILD / "catalog.luau").is_file() and not unadapted(BUILD)
                     and "### Imagery" in (BUILD / "engine/guide_text.luau").read_text(), "build/design-lab is not integrated")
class LiveBuild(unittest.TestCase):
    def test_integrated_build_is_consistent(self):
        core = (BUILD / "engine/guide_text.luau").read_text()
        version = int(re.search(r"^M\.VERSION = (\d+)$", core, re.M)[1])
        self.assertIn(f"Guide version {version}.", core)
        catalog = (BUILD / "catalog.luau").read_text()
        texts = {m[1]: gg.read_blob(BUILD / "engine/pack", m[2]) for m in gg.ROW.finditer(catalog)}
        gg.check(dict(texts, core=core))
        for m in gg.ROW.finditer(catalog):
            self.assertEqual(gg.adapt(m[1], texts[m[1]], m[3].strip('"')), texts[m[1]], m[1])
            for target in re.findall(r"\]\((guide/[^)\s]+)\)", texts[m[1]]):
                self.assertIn(target, texts, f"{m[1]} links {target}")


class Units(Scratch):
    def test_pen_calls_take_design_lab_signature(self):
        text = 'Generate("ai", heroId, "Fern, macro, soft light")\nGenerate("svg", frameId, prompt)'
        self.assertEqual(gg.adapt("guide/x", text), 'Generate(heroId, "Fern, macro, soft light", "image")\nGenerate(frameId, prompt, "svg")')

    def test_links_become_guide_topics(self):
        text = "See [generate.md](../generate.md#cutouts) and [colors](palette-generation.md) and [site](https://x.dev/a.md)."
        out = gg.adapt("guide/out-skills-pen-dev-guide-logo", text, "out/skills/pen-dev/guide/logo.md")
        self.assertIn("](guide/out-skills-pen-dev-generate)", out)
        self.assertIn("](guide/out-skills-pen-dev-guide-palette-generation)", out)
        self.assertIn("](https://x.dev/a.md)", out)
        self.assertTrue(out.startswith("> " + gg.NOTE))
        other = gg.adapt("guide/better-colors", "---\nname: c\n---\n\nUse [p](palette-generation.md).", "pencil/skills/better-colors/SKILL.md")
        self.assertIn("---\n\n> " + gg.LINK_NOTE, other)
        self.assertIn("](guide/pencil-skills-better-colors-palette-generation)", other)
        self.assertEqual(gg.guide_id("pencil/skills/better-colors/SKILL.md"), "guide/better-colors")

    def test_check_rejects_old_instructions(self):
        for bad in ['Generate("stock", id, "fern")', "You can't generate images.", 'use `"stock"`']:
            with self.assertRaises(ValueError):
                gg.check({"guide/x": bad})
        gg.check({"guide/x": gg.GENERATE_MD})

    def test_split_modules_round_trip(self):
        root = self.dir / "design-lab"
        pack = root / "engine/pack"
        pack.mkdir(parents=True)
        big = "Use Generate(\"ai\", heroId, \"é\")\n" + ("ü]]x" * (gg.SPLIT // 2))
        key = gg.write_blob(pack, big)
        self.assertTrue((pack / f"{key}_1.luau").is_file())
        self.assertEqual(gg.read_blob(pack, key), big)
        (root / "catalog.luau").write_text('return {\n{id="guide/big",kind="guide",title="Big",body="%s",path="notes/big.md"},\n'
                                           '{id="shader/a",kind="shader",title="A",body="%s",path="a.glsl"}\n}\n' % (key, key))
        out = gg.adapt_pack(root)
        self.assertIn('Generate(heroId, "é", "image")', out["guide/big"])
        catalog = (root / "catalog.luau").read_text()
        new = re.search(r'id="guide/big".*?body="(b[0-9a-f]+)"', catalog)[1]
        self.assertNotEqual(new, key)
        self.assertIn(f'id="shader/a",kind="shader",title="A",body="{key}"', catalog)
        self.assertEqual(gg.read_blob(pack, new), out["guide/big"])
        if COMPILE:
            for f in pack.glob("*.luau"):
                self.assertEqual(compiles(f).returncode, 0, f.name)

    def test_workflow(self):
        text = (LAB / "workflow.md").read_text()
        self.assertNotIn("]]", text)  # pasted into a Luau long string
        self.assertIsNone(gg.INCOMPATIBLE.search(text))
        for needed in ['Generate(layer, prompt, "image")', "design_generate({ticket})", 'status="needs_agent"',
                       "design_svg({did, target, expectedVersion, svg})", "design_media({did, base64, target, expectedVersion})",
                       "design_svg({svg, name})", "Do not assume it exists", "GPT Image", "localImage"]:
            self.assertIn(needed, text)
        self.assertNotIn("design_generate with did, prompt", text)


if __name__ == "__main__":
    unittest.main()
