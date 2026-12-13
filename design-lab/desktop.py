"""Build a private copy of the ZGX shell for the Design Lab launcher."""
import shutil
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent


def build():
    ui = HERE.parent / "apps/zgx/ui"
    dest = HERE / "build/ui"
    dest.parent.mkdir(exist_ok=True)
    builtin = dest.parent / "plugins-builtin"
    shutil.copytree(ui.parent / "plugins-builtin", builtin, dirs_exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as td:
        tmp = Path(td) / "ui"
        shutil.copytree(ui, tmp, symlinks=True)
        screens = tmp / "screens"
        shutil.copyfile(HERE / "desktop.luau", screens / "panel/board.luau")

        shutil.copyfile(HERE / "feedback.luau", screens / "panel/feedback.luau")

        def patch(path, before, after):
            f = screens / (path + ".luau")
            text = f.read_text()
            if text.count(before) != 1:
                raise ValueError(f"{path}: missing or ambiguous anchor {before}")
            f.write_text(text.replace(before, after))

        panel = "panel/init"
        patch(panel, 'local state = require("@app/screens/panel/state")',
              'local state = require("@app/screens/panel/state")\nlocal Board = require("@app/screens/panel/board")')
        patch(panel, 'local page = tab.page\n\tif type(page) == "table" and page.plugin ~= tab.plugin then',
              """local page = tab.page
    if tab.plugin == "design-lab" and tab.kind == "design-feedback" then
        Board.feedback(tab)
        return
    end
    if type(page) == "table" and page.plugin ~= tab.plugin then""")
        patch(panel, 'local k = state.key(session, nil, page)',
              '''local k = if tab.plugin == "design-lab" and page and page.id == "workspace"
        then (route_key() or state.NO_PROJECT) else state.key(session, nil, page)
    if tab.plugin == "design-lab" and type(tab.data) == "table" and tab.data.alongside then
        Board.alongside(tab)
        return
    end''' )
        patch(panel, 'ui.show(new_pinned, ui.div { shrink = 0, ml = "$space.1", new_tab_button() }),',
              '''ui.show(new_pinned, ui.div { shrink = 0, ml = "$space.1", new_tab_button() }),
        Board.controls(key, shell_view, CHIP_H),''')
        patch(panel, 'provide = { tab = { kind = tab.plugin_kind, title = tab.title, data = tab.data } },',
              '''provide = Board.context(k, tab),''')
        patch("panel/home", 'local letters: { [string]: () -> () } = {}', '''
    local board = require("@app/screens/panel/board")
    if board.available() then
        table.insert(choices, 1, {id="panel-open-design",icon="palette",label="Designs",key="D",
            run=function() board.gallery(props.key) end})
    end
    local letters: { [string]: () -> () } = {}''')
        patch("panel/home", 'label = locale.t(c.label), key = c.key,',
              'label = if c.id == "panel-open-design" then c.label else locale.t(c.label), key = c.key,')
        # Copy only the foreground board across New Chat -> actual session.
        # The project can still keep its own independent collection of tabs.
        commands = "chat/zeron_commands"
        patch(commands, 'M.CATALOG = {', '''M.CATALOG = {
    { name = "pen", detail = "Open a .pen project in Design Lab", chat = false },''')
        patch(commands, 'if c.chat and not in_chat then', '''if c.name == "pen" and not require("@app/screens/panel/board").available() then
            continue
        end
        if c.chat and not in_chat then''')
        patch(commands, 'detail = locale.s(`chat.zeron_commands.{c.name}`),',
              'detail = if c.name == "pen" then c.detail else locale.s(`chat.zeron_commands.{c.name}`),')
        patch(commands, 'if name == "model" then', '''if name == "pen" then
        ui.invoke("app.run_menu_command", "design-lab/open-pen")
    elseif name == "model" then''')
        # Local file selection also works on New Chat without an agent catalog.
        patch("chat/completions", 'elseif given["/"] == nil then', '''elseif given["/"] == nil then
            for _, row in ZeronCommands.rows({}, b.in_chat()) do
                if row.zeron == "pen" then given["/"] = { row } end
            end''')
        composer = "chat/composer"
        patch(composer, 'local warm = Warm.bind {', """local feedback = require("@app/screens/panel/feedback")
    feedback.bind(function()
        if session_id:peek() or where.blocked:peek() or not model:peek() then return nil end
        return where.plan(), {
            model=model:peek(), effort=effort:peek(), fast=fast:peek(), options=options:peek(),
            access=access:peek(), plan=plan:peek(), checkout=checkout:peek(),
        }
    end)
    local warm = Warm.bind {""")
        patch(composer, 'local typed, carried, raw_draft, raw_atoms = shared.take()',
              '''local Board = require("@app/screens/panel/board")
        local activeBoard = if not session_id:peek() then Board.foreground() else nil
        local typed, carried, raw_draft, raw_atoms = shared.take()''')
        for ident in ("id", "chat_id"):
            marker = f"route.open_session({ident})"
            patch(composer, marker, marker + f"\n                Board.follow(activeBoard, {ident})")
        if dest.exists():
            shutil.rmtree(dest)
        tmp.rename(dest)


if __name__ == "__main__":
    build()
