"""Prepare a local Cargo path override for the pinned ZGX script host.
Use a private copy, never writing to Cargo's shared checkouts.
"""
import json
import re
import os
from pathlib import Path
import subprocess
import tomllib

HERE = Path(__file__).resolve().parent
REV = '72036e0f9f52f0042011cc0a363ab40b304dac0c'
MANIFEST = HERE.parent / 'apps/zgx/Cargo.toml'


def prepare():
    git = Path(os.environ.get('CARGO_HOME', Path.home()/'.cargo'))/'git/checkouts'
    lock = tomllib.loads(MANIFEST.with_name("Cargo.lock").read_text())
    package = next(p for p in lock["package"] if p['name'] == 'zgx-script')
    if not package['source'].endswith('#'+REV):
        raise ValueError("Recheck the middle-button bindings against the new ZGX revision")
    src = next((d for d in git.glob('zgx-*/'+REV[:7]+'*')
                if (d/'crates/zgx-script/src/node.rs').exists() and
                subprocess.check_output(['git','-C',d,'rev-parse','HEAD'], text=True).strip()==REV), None)
    if not src:
        raise ValueError("Run cargo fetch --locked --manifest-path apps/zgx/Cargo.toml first")
    base = HERE/'build'/('native-'+REV[:7])
    if not (base/"vendor/mlua/Cargo.toml").exists():
        base.mkdir(parents=True,exist_ok=True)
        subprocess.run(['git','-C',src,'archive','--format=tar','-o',base/'src.tar',REV],check=True)
        subprocess.run(['tar','-C',base,'-xf',base/'src.tar'],check=True)
        (base/'src.tar').unlink()

    workspace = tomllib.loads((base/"Cargo.toml").read_text())["workspace"]["package"]
    overrides = []
    for crate in ("zgx-script", "zgx-gpu", "zgx-desktop"):
        relative = f"crates/{crate}/Cargo.toml"
        manifest = base/relative
        spec = subprocess.check_output(["git","-C",src,"show",REV+":"+relative],text=True)
        for k, v in sorted(workspace.items(), key=lambda pair: -len(pair[0])):
            spec = spec.replace(k+".workspace = true",k+" = "+json.dumps(v))
        # Preserve the locked git identity so all three overrides share one graph.
        spec = re.sub(r'path = "\.\./[^"]+"', f'git = "https://github.com/zeronsh/zgx", rev = "{REV}"', spec)
        if manifest.read_text() != spec:
            manifest.write_text(spec)
        overrides.append(str(manifest.parent))

    def update(name, replacements, crate="zgx-script"):
        path = 'crates/'+crate+'/src/'+name+'.rs'
        s = subprocess.check_output(['git','-C',src,'show',REV+':'+path],text=True)
        for old, new in replacements:
            if s.count(old)!=1:
                raise ValueError("Missing anchor in "+name)
            s=s.replace(old,new)
        if s != (base/path).read_text():
            (base/path).write_text(s)

    update("node", [
        ("impl UserData for BitmapUd {", "impl UserData for BitmapUd {\n"+(HERE/"bitmap.rs").read_text()),
        ("pub aux_click: Option<Handler>,", """pub aux_click: Option<Handler>,
    pub aux_press: Option<Handler>,
    pub aux_release: Option<Handler>,"""),
        ('"on_aux_click" =>', '''"on_aux_press" => &mut events.rare.get_or_insert_default().aux_press,
        "on_aux_release" => &mut events.rare.get_or_insert_default().aux_release,
        "on_aux_click" =>''')])
    anchor = "    if let Some(handler) = &rare.aux_click {"
    update("lower", [(anchor, (HERE/'middle.rs').read_text()+anchor)])
    import tile_patch
    update("canvas/tiles", tile_patch.EDITS, "zgx-gpu")
    import pacing_patch
    update("canvas", pacing_patch.BACKDROPS, "zgx-gpu")
    update("application", pacing_patch.APPLICATION, "zgx-desktop")
    update("lib", pacing_patch.LOADED)
    update("elements_report", pacing_patch.ELEMENTS)
    print("paths = "+json.dumps(overrides))


if __name__ == "__main__":
    prepare()
