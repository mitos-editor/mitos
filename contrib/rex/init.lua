-- Load from the Rex server's init.lua with require("mitos.init").
if not rex.plugin then
    return
end

rex.plugin({ name = "mitos", module = "mitos.navigator" })

-- A filesystem path is meaningful only on the host that supplied it. Never
-- guess between editors or use whichever terminal happens to have focus.
local function navigator(block_id)
    local blocks = assert(rex.session.list_blocks({})).blocks
    local source
    for _, block in ipairs(blocks) do
        if block.block_id == block_id then
            source = block
            break
        end
    end
    assert(source and source.flavor == "com.superlogical.fs.browser"
        and source.host_id and source.window_id, "Select a file in a Rex browser")
    local target
    for _, block in ipairs(blocks) do
        if block.flavor == "computer.mitos.navigator"
            and block.window_id == source.window_id and block.host_id == source.host_id then
            assert(not target, "More than one Mitos navigator in this window on this host")
            target = block.block_id
        end
    end
    assert(target, "Open a Mitos navigator in this window on the same host")
    return assert(rex.block(target, "computer.mitos"))
end

rex.action({
    name = "mitos_open_selected",
    title = "Open selected file in Mitos",
    run = function(ctx)
        local editor = navigator(ctx.block_id)
        local browser = assert(rex.block(ctx.block_id, "com.superlogical.fs"))
        local items = assert(browser:selected({})).items
        assert(items and #items == 1 and items[1].kind == "file", "Select one file")
        return assert(editor:open({ path = items[1].path }))
    end,
})
