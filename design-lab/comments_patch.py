"""Comment tool on the board: rail button and C, a pin with an entry at the
press, Enter saves through source.comment and queues the thread with
board.add; Queue on an existing thread's card. Logic in overlay/tab/pin_tool.luau.

integrate(root, patch) runs on the integrated Luau, before id normalization.
"""

CANVAS = [
    # A press with the comment tool: the pin tool's, nothing else on the board.
    # Space and the middle button keep panning (handled before and apart).
    ('\t\tif t == "eyedrop" then\n\t\t\td.kind = "noop"\n\t\t\ttool:set("move")',
     '\t\tif t == "comment" then\n'
     '\t\t\td.kind = "noop"\n'
     '\t\t\tlocal pin_hook = (props :: any).comment\n'
     '\t\t\tif pin_hook then\n'
     '\t\t\t\tpin_hook.press(e.local_x, e.local_y, cx, cy)\n'
     '\t\t\tend\n'
     '\t\t\treturn\n'
     '\t\tend\n'
     '\t\tif t == "eyedrop" then\n\t\t\td.kind = "noop"\n\t\t\ttool:set("move")'),
    # C arms it, Escape cancels it (before Escape's "back to Move").
    ('\t\tif key == "Escape" and tool:peek() ~= "move" then',
     '\t\tdo\n'
     '\t\t\tlocal pin_hook = (props :: any).comment\n'
     '\t\t\tif pin_hook and pin_hook.key(k) then\n'
     '\t\t\t\treturn true\n'
     '\t\t\tend\n'
     '\t\tend\n'
     '\t\tif key == "Escape" and tool:peek() ~= "move" then'),
]

SHELL = [
    # The controller, beside the comments' own state.
    ('\tlocal cmt = { open = ui.use_state(nil :: string?), resolved = ui.use_state(false) }',
     '\tlocal pin_tool = require("./pin_tool").new({\n'
     '\t\ttool = tool,\n'
     '\t\tstate = ui.use_state,\n'
     '\t\tindex = function(): any\n'
     '\t\t\treturn if api and api.index then api.index:peek() else nil\n'
     '\t\tend,\n'
     '\t\tview = function(): any\n'
     '\t\t\treturn if api_ready:get() and api and api.view then api.view:get() else nil\n'
     '\t\tend,\n'
     '\t\tcomment = source.comment,\n'
     '\t\tdid = function(): string?\n'
     '\t\t\treturn source.did\n'
     '\t\tend,\n'
     '\t\tfocus = function()\n'
     '\t\t\tif api and api.focus then\n'
     '\t\t\t\tapi.focus()\n'
     '\t\t\tend\n'
     '\t\tend,\n'
     '\t\ttoast = function(text: string)\n'
     '\t\t\tToast.show({ title = text })\n'
     '\t\tend,\n'
     '\t})\n'
     '\tlocal cmt = { open = ui.use_state(nil :: string?), resolved = ui.use_state(false) }'),
    # Pins on the board while the tool is armed, as in the Comments tab.
    ('if left_tab:get() ~= "comments" or not api_ready:get()',
     'if (left_tab:get() ~= "comments" and not pin_tool.showing()) or not api_ready:get()'),
    ('return left_tab:get() ~= "comments"\n',
     'return left_tab:get() ~= "comments" and not pin_tool.showing()\n'),
    ('prefix = "board-comment",',
     'prefix = "board-comment",\n\t\t\tqueue = pin_tool.queue_thread,'),
    # The new pin and its entry, in the layer over the Canvas.
    ('-- (N2) the Variations bar for a node an agent made versions of',
     'pin_tool.layer(L, function(): any\n'
     '\t\t\treturn { w = width:get(), h = pre.hgt:get() }\n'
     '\t\tend),\n'
     '\t\t-- (N2) the Variations bar for a node an agent made versions of'),
    # The Canvas hands presses and keys to it.
    ('\t\t\ttool = tool,\n\t\t\tchrome = false,',
     '\t\t\ttool = tool,\n\t\t\tcomment = pin_tool.hook,\n\t\t\tchrome = false,'),
    # The rail button, after the tools.
    ('\ttable.insert(rail_btns, ui.div { w = 20, h = 1, bg = L.border, shrink = 0 })',
     '\ttable.insert(\n'
     '\t\trail_btns,\n'
     '\t\trail_btn {\n'
     '\t\t\tid = "tool-comment",\n'
     '\t\t\tlabel = "Comment  C",\n'
     '\t\t\ticon = "message",\n'
     '\t\t\ton = pin_tool.active,\n'
     '\t\t\ton_click = pin_tool.toggle,\n'
     '\t\t}\n'
     '\t)\n'
     '\ttable.insert(rail_btns, ui.div { w = 20, h = 1, bg = L.border, shrink = 0 })'),
]

COMMENTS_UI = [
    # Queue on a thread's card, where the card is given `queue` (the board's).
    ('\t\t\tsmall_btn(L, `{p}-delete`, "Delete comment", "trash", function()',
     '\t\t\tif o.queue then small_btn(L, `{p}-queue`, "Queue for revision", "sparkles", function()\n'
     '\t\t\t\to.queue(t)\n'
     '\t\t\tend) else ui.div {},\n'
     '\t\t\tsmall_btn(L, `{p}-delete`, "Delete comment", "trash", function()'),
    ('act = o.act,\n\t\t\t\t\tnames = o.names(),',
     'act = o.act,\n\t\t\t\t\tqueue = o.queue,\n\t\t\t\t\tnames = o.names(),'),
]


def integrate(root, patch):
    patch(root, "tab/canvas", CANVAS)
    patch(root, "tab/shell", SHELL)
    patch(root, "tab/comments_ui", COMMENTS_UI)
