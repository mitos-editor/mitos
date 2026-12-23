-- The executable is a server-side choice, never a block argument. Use an
-- absolute path here if ms is not on the Rex server's PATH.
local ms = "ms"

local function absolute(path)
    return type(path) == "string" and
        (path:match("^/") or path:match("^%a:[/\\]") or path:match("^\\\\"))
end

-- Pass paths, text and structured arguments as JSON, never through a shell.
local function request(self, method, args)
    local message = {}
    for key, value in pairs(args or {}) do
        message[key] = value
    end
    message.method = method
    if method == "open" and not absolute(message.path) then
        return nil, "Expected an absolute path on the editor host"
    end
    if method == "set_quicklist" then
        for _, entry in ipairs(message.entries) do
            if type(entry) ~= "table" or not absolute(entry.path) then
                return nil, "Expected an absolute path for each quicklist entry"
            end
        end
        message.entries = rex.json.array(message.entries)
    end
    local result, err = rex.exec({ ms, "--remote", self.options.listener, "--json" }, {
        stdin = rex.json.encode(message),
        timeout = 9,
    })
    if not result then
        return nil, err
    elseif result.timed_out then
        return nil, "Mitos did not respond in time"
    elseif not result.ok then
        return nil, result.stderr:match("^%s*(.-)%s*$")
    end

    local reply, why = rex.json.decode(result.stdout)
    if not reply then
        return nil, why
    end
    -- Lua loses the distinction between empty arrays and empty objects.
    if reply.buffers then
        reply.buffers = rex.json.array(reply.buffers)
    elseif reply.diagnostics then
        reply.diagnostics = rex.json.array(reply.diagnostics)
    elseif reply.quicklist then
        reply.quicklist.entries = rex.json.array(reply.quicklist.entries)
    end
    return reply
end

-- The command line can include a multiline cause chain. Keep the primary
-- error in the pane and leave the full message available to method callers.
local function summary(message)
    return (message:match("^[^\r\n]*"):gsub("%c", " "))
end

local function label(item)
    local path = item.path or ""
    local dir, name = path:match("^(.*)[/\\]([^/\\]+)$")
    name = name or ("[scratch " .. (item.id or item.buffer or "?") .. "]")
    if item.line then
        name = name .. ":" .. item.line
    end
    if item.message then
        name = item.severity .. "  " .. name .. "  " .. item.message
    elseif dir then
        name = name .. "  " .. dir
    end
    local marker = item.current and ">" or " "
    return marker .. (item.modified and "+ " or "  ") .. name:gsub("%c", " ")
end

-- Keep snapshots out of the persisted block state. Selection text is
-- returned only to an explicit method call and never enters the view.
local function refresh(self, mode)
    local cache = self.cache
    cache.mode = mode or cache.mode or "buffers"
    local data, err = request(self, cache.mode)
    cache.error = err
    cache.rows, cache.items, cache.list = {}, {}, nil
    cache.selected = 1
    if data then
        local list = data.quicklist
        cache.items = list and list.entries or data[cache.mode]
        cache.revision = list and list.revision
        for i, item in ipairs(cache.items) do
            if list then
                item.current = list.current == i - 1
            end
            if item.current then
                cache.selected = i
            end
            cache.rows[i] = label(item)
        end
    end
    self:redraw()
end

local function move(delta)
    return function(self)
        local cache = self.cache
        if cache.list then
            cache.selected = cache.list:move(cache.selected, delta)
            cache.error = nil
            self:redraw()
        end
    end
end

local function visit(self)
    local cache = self.cache
    local item = cache.items and cache.items[cache.selected]
    if not item then
        return
    end
    local reply, err
    if cache.mode == "quicklist" then
        reply, err = request(self, "jump_quicklist", { index = cache.selected - 1, revision = cache.revision })
    else
        reply, err = request(self, "focus", { buffer = item.id or item.buffer, version = item.version, offset = item.start })
    end
    if not reply then
        cache.error = err
        self:redraw()
    elseif cache.mode == "diagnostics" then
        cache.error = nil
        self:redraw()
    else
        refresh(self)
    end
end

local function method(name, args, description, changes_view)
    return {
        args = args,
        description = description,
        run = function(self, values)
            local reply = assert(request(self, name, values))
            if changes_view then
                self:after(0, function() refresh(self) end)
            end
            return reply
        end,
    }
end

local selected = rex.tui.style({ reverse = true })
local title = rex.tui.style({ bold = true })
local warning = rex.tui.style({ fg = "red" })
local hints = {
    { key = "b", label = "buffers" },
    { key = "d", label = "diagnostics" },
    { key = "q", label = "quicklist" },
    { key = "r", label = "refresh" },
    { key = "enter", label = "visit" },
}

rex.block_type({
    name = "computer.mitos.navigator",
    title = "Mitos",
    description = "Browse a running Mitos editor's buffers, diagnostics and quicklist",
    options = { listener = "string" },
    methods = {
        buffers = method("buffers", {}, "List open buffers"),
        diagnostics = method("diagnostics", {}, "Read diagnostics from open buffers"),
        selection = method("selection", { text = "boolean?" }, "Read selection ranges and optionally text"),
        quicklist = method("quicklist", {}, "List saved locations"),
        open = method("open", { path = "string", line = "integer?", column = "integer?" }, "Open a file", true),
        focus = method("focus", { buffer = "string", version = "integer?", offset = "integer?" }, "Visit a buffer", true),
        jump_quicklist = method("jump_quicklist", { revision = "integer", index = "integer" }, "Visit a saved location", true),
        set_quicklist = method("set_quicklist", { entries = "array" }, "Replace saved locations", true),
    },
    keys = {
        b = function(self) refresh(self, "buffers") end,
        d = function(self) refresh(self, "diagnostics") end,
        q = function(self) refresh(self, "quicklist") end,
        r = function(self) refresh(self) end,
        j = move(1), down = move(1),
        k = move(-1), up = move(-1),
        enter = visit,
    },
    on = {
        focus = function(self, event)
            if event.focused then refresh(self) end
        end,
        mouse = function(self, event)
            local list = self.cache.list
            if list and event.kind == "press" and event.button == "left" then
                local index = list:at(event.x, event.y - 1)
                if index then
                    self.cache.selected = index
                    visit(self)
                end
            end
        end,
    },
    draw = function(self, frame)
        local cache = self.cache
        if not cache.mode then
            cache.mode = "buffers"
            self:after(0, function() refresh(self) end)
        end
        local head, rest = frame:cut_top(1)
        head:print(1, 1, title("Mitos  " .. self.options.listener), " / ", cache.mode)
        if frame.height < 3 then return end
        local body, foot = rest:cut_bottom(1)
        if cache.error and #cache.rows == 0 then
            body:print(1, 1, warning("Could not load " .. cache.mode))
            if body.height > 1 then
                body:print(1, 2, summary(cache.error))
            end
            foot:hints({ { key = "r", label = "retry" } })
            return
        end
        if cache.rows and #cache.rows > 0 then
            cache.list = body:list({
                items = cache.rows, selected = cache.selected,
                selected_style = selected, last = cache.list,
            })
        else
            body:print(1, 1, cache.rows and ("No " .. cache.mode) or "Loading…")
        end
        if cache.error then
            foot:print(1, 1, warning(summary(cache.error)))
        else
            foot:hints(hints)
        end
    end,
})
