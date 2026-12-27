-- SPDX-License-Identifier: AGPL-3.0-only
-- Once: takes the person's KOReader settings from Android's folder over to KOReader here. Android's folder is
-- only read. What belongs to that device or its paths stays behind, and what is there already here is kept as
-- NAME.before-import. Prints counts, never names or values. In the program's folder:
--     ./luajit koreader-from-android.lua /android/media/0/koreader "$KO_HOME" /android/media/0
package.path = "frontend/?.lua;" .. package.path
package.cpath = "common/?.so;" .. package.cpath
local dump, lfs = require("dump"), require("libs/libkoreader-lfs")
local from, to, storage = arg[1], arg[2], arg[3]

-- Of the device, its light, its keys, its power and its places; the names are KOReader's. Not last_migration_date:
-- without it KOReader would convert settings that are converted already.
local LEAVE = {
    "^android_", "^disable_android", "^frontlight", "^is_frontlight", "^fl_", "warmth", "^natural_light", "rotation", "_dpi$", "^fullscreen",
    "^screensaver", "^input_", "^home_dir$", "^lastdir$", "^lastfile$", "^device_id$", "^color_rendering$", "^extra_plugin_paths$",
    "^cover_image", "^haptic", "charging_led", "^external_keyboard", "^wifi_", "wifi", "suspend", "sleepcover", "^SSH", "^dev_", "^debug", "^emulator",
}
local function stays(key)
    if type(key) ~= "string" then return false end
    for _, pattern in ipairs(LEAVE) do if key:find(pattern) then return true end end
end

-- Android's names for the storage that both systems share. Gone (nil) if it is a place only Android has.
local function place(text)
    for _, root in ipairs{ "/storage/emulated/0", "/sdcard", "/data/media/0" } do
        if text == root or text:sub(1, #root + 1) == root .. "/" then return storage .. text:sub(#root + 1) end
    end
    if text:find("^/data/") or text:find("^/system/") or text:find("^/storage/") then return nil end
    return text
end
local function carried(value)
    if type(value) == "string" then return place(value) end
    if type(value) ~= "table" then return value end
    local new = {}
    for key, inner in pairs(value) do
        if type(key) == "string" then key = place(key) end
        if key ~= nil then new[key] = carried(inner) end
    end
    return new
end

-- A settings file is a program: run without anything it could call.
local function read(path)
    local program = loadfile(path)
    local ok, value = pcall(program and setfenv(program, {}) or error)
    return ok and type(value) == "table" and value or nil
end
local function write(path, value)
    if lfs.attributes(path) and not lfs.attributes(path .. ".before-import") then assert(os.rename(path, path .. ".before-import")) end
    local file = assert(io.open(path .. ".new", "w"))
    assert(file:write("return ", dump(value, nil, true), "\n"))
    file:close()
    assert(read(path .. ".new"), "what was written cannot be read again")
    assert(os.rename(path .. ".new", path))
end

local settings = assert(read(from .. "/settings.reader.lua"), "no settings to take over")
local new, taken, left = {}, 0, 0
for key, value in pairs(settings) do
    if not stays(key) then new[key] = carried(value) end
    if new[key] ~= nil then taken = taken + 1 else left = left + 1 end
end
new.home_dir, new.color_rendering = storage .. "/Document", false
-- The reading statistics' database stays behind (below), so KOReader must not expect one.
if type(new.statistics) == "table" then new.statistics.convert_to_db = nil end
lfs.mkdir(to)
write(to .. "/settings.reader.lua", new)
-- The plugins' own files, KOReader's changed defaults. Not the reading statistics and other databases: two
-- systems would each go on writing their own copy.
local files, broken = 0, 0
lfs.mkdir(to .. "/settings")
for name in lfs.dir(from .. "/settings") do
    if name:find("%.lua$") then
        local value = read(from .. "/settings/" .. name)
        if name == "lookup_history.lua" then -- a log in a form of its own, without paths
            local old, new = assert(io.open(from .. "/settings/" .. name, "rb")), assert(io.open(to .. "/settings/" .. name, "wb"))
            assert(new:write(old:read("*a"))) old:close() new:close() files = files + 1
        elseif value then
            write(to .. "/settings/" .. name, carried(value)) files = files + 1
        else broken = broken + 1 end
    end
end
local defaults = read(from .. "/defaults.custom.lua")
if defaults then write(to .. "/defaults.custom.lua", defaults) end
print(("settings taken over: %d, left behind: %d; plugins' files: %d, unreadable: %d; changed defaults: %s"):format(taken, left, files, broken, defaults and "yes" or "no"))
