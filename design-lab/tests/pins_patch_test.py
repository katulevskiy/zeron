#!/usr/bin/env python3
"""comments_patch.py against the assembled tab files: every anchor applies once,
the inserted wiring is there, and the patched Luau still parses.
Run from the checkout root after assembly: python3 -B design-lab/tests/pins_patch_test.py"""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE))
from build import patch  # noqa: E402
import comments_patch  # noqa: E402

FILES = ["tab/canvas", "tab/shell", "tab/comments_ui"]
EXPECT = {
    "tab/canvas": ['if t == "comment" then', "pin_hook.press(e.local_x, e.local_y, cx, cy)", "pin_hook.key(k)"],
    "tab/shell": ['require("./pin_tool").new({', 'id = "tool-comment"', "comment = pin_tool.hook,",
                  "queue = pin_tool.queue_thread,", "pin_tool.layer(L,",
                  'not pin_tool.showing()) or not api_ready:get()',
                  'return left_tab:get() ~= "comments" and not pin_tool.showing()'],
    "tab/comments_ui": ['`{p}-queue`, "Queue for revision"', "queue = o.queue,"],
}


def main():
    built = HERE / "build/design-lab"
    if not (built / "tab/shell.luau").is_file():
        print("SKIP: assemble first (design-lab/build/design-lab missing)")
        return
    scratch = Path(os.environ.get("DEVTMP", Path.home() / "Documents/dev/tmp"))
    scratch.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=scratch, prefix="pins-patch-") as tmp:
        root = Path(tmp)
        shutil.copytree(built / "tab", root / "tab")
        shutil.copy(HERE / "overlay/tab/pin_tool.luau", root / "tab/pin_tool.luau")
        if "pin_tool" in (root / "tab/shell.luau").read_text():
            comments_patch.integrate(root, lambda r, file, pairs: patch(
                r, file, [(after, before) for before, after in reversed(pairs)]))
        before = {f: (root / (f + ".luau")).read_text() for f in FILES}
        comments_patch.integrate(root, patch)
        for f in FILES:
            text = (root / (f + ".luau")).read_text()
            assert text != before[f], f"{f} unchanged"
            for want in EXPECT[f]:
                assert text.count(want) == 1, f"{f}: {want!r} x{text.count(want)}"
        # Twice is an error, not a silent double insertion.
        try:
            comments_patch.integrate(root, patch)
        except ValueError:
            pass
        else:
            raise AssertionError("second integrate should fail on its anchors")
        if shutil.which("luau-analyze"):
            names = [f.split("/")[1] + ".luau" for f in FILES] + ["pin_tool.luau"]
            out = subprocess.run(["luau-analyze", *names], cwd=root / "tab", capture_output=True, text=True).stdout
            bad = [line for line in out.splitlines() if "SyntaxError" in line]
            assert not bad, "\n".join(bad)
    print("pins_patch_test ok")


if __name__ == "__main__":
    main()
