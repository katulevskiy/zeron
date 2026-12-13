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

    def update(name, replacements, crate="zgx-script", ext="rs"):
        path = 'crates/'+crate+'/src/'+name+'.'+ext
        s = subprocess.check_output(['git','-C',src,'show',REV+':'+path],text=True)
        for edit in replacements:
            for old, new in (edit(s) if callable(edit) else [edit]):
                if s.count(old) != 1:
                    raise ValueError(f"Missing or duplicate anchor in {name}: {old[:64]}")
                s = s.replace(old, new)
        if s != (base/path).read_text():
            (base/path).write_text(s)

    update("io", [
        ("pub(crate) type Picked =", (HERE / "pen_assets.rs").read_text() + "\npub(crate) type Picked ="),
        ('let picker = picker(opts, "Open")?;', """let project = cfg!(target_os="linux") && opts.as_ref()
                    .and_then(|t| t.get::<bool>("pen_assets").ok()).unwrap_or(false);
                let mut picker = picker(opts, "Open")?;
                if project {
                    picker.multiple = false;
                    picker.title = "Open design including linked .pen images, shaders and scripts".into();
                }"""),
        ("Ok(Value::List(paths.iter().map(|p| file_value(p)).collect()))", """#[cfg(target_os="linux")]
                    if project && let [path] = paths.as_slice()
                        && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pen")) {
                        let file = path.clone();
                        let (tell, mut heard) = zgx::task::latest::<Option<Vec<(String,String)>>>();
                        std::thread::spawn(move || tell.send(pen_assets::read(&file)));
                        if let Some(Some(assets)) = heard.recv().await
                            && let Value::Map(fields) = file_value(path) {
                            let mut fields = fields.to_vec();
                            let items = assets.into_iter().map(|(url, data)|
                                Value::record([("url", Value::Str(url.into())), ("data", Value::Str(data.into()))]));
                            fields.push((Rc::from("penAssets"), Value::List(items.collect())));
                            return Ok(Value::List(vec![Value::record(fields)].into()));
                        }
                    }
                    Ok(Value::List(paths.iter().map(|p| file_value(p)).collect()))""")])
    import board_patch_native as board
    import frame_clock_patch
    update("timers", frame_clock_patch.TIMERS)
    update("node", frame_clock_patch.NODE + board.NODE + [
        ("impl UserData for BitmapUd {", "impl UserData for BitmapUd {\n"+(HERE/"bitmap.rs").read_text()),
        ("pub aux_click: Option<Handler>,", """pub aux_click: Option<Handler>,
    pub aux_press: Option<Handler>,
    pub aux_release: Option<Handler>,"""),
        ('"on_aux_click" =>', '''"on_aux_press" => &mut events.rare.get_or_insert_default().aux_press,
        "on_aux_release" => &mut events.rare.get_or_insert_default().aux_release,
        "on_aux_click" =>''')])
    anchor = "    if let Some(handler) = &rare.aux_click {"
    update("lower", [(anchor, (HERE/'middle.rs').read_text()+anchor)])
    import lod_patch, hierarchy_patch
    import tile_patch
    import gpu_parent_patch as parents
    board.install(base)
    import raster_patch
    update("lib", raster_patch.RENDERER + [lod_patch.renderer] + board.RENDERER + parents.RENDERER, "zgx-gpu")
    update("draw", lod_patch.FILTER, "zgx-gpu", "wgsl")
    update("canvas/tiles", tile_patch.EDITS + raster_patch.TILES + [lod_patch.edits] + hierarchy_patch.TILES + frame_clock_patch.TILES + parents.TILES, "zgx-gpu")
    update("canvas/tiles/tests", frame_clock_patch.TESTS + [("use super::*;", "use super::*;\n" + (HERE/"tests/lod.rs").read_text())] + parents.TESTS, "zgx-gpu")
    import pacing_patch
    update("canvas", pacing_patch.BACKDROPS + raster_patch.CANVAS + hierarchy_patch.CANVAS + frame_clock_patch.CANVAS + board.CANVAS + parents.CANVAS, "zgx-gpu")
    update("application", pacing_patch.APPLICATION + frame_clock_patch.APPLICATION, "zgx-desktop")
    update("lib", pacing_patch.LOADED + frame_clock_patch.HOST)
    update("elements_report", pacing_patch.ELEMENTS)
    print("paths = "+json.dumps(overrides))


if __name__ == "__main__":
    prepare()
