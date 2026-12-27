-- SPDX-License-Identifier: AGPL-3.0-only
--- SDL's window with pictures handed to the compositor straight from shared memory. SDL itself takes them through
-- OpenGL, which without the GPU costs 100 ms for each, however small the change; this costs what is copied.
-- SDL keeps the window, its size and all input; it must have no renderer, or both would hand over pictures.

local ffi = require("ffi")
local util = require("ffi/util")
local C = ffi.C
require("ffi/posix_h")

for _, declaration in ipairs{
    "int memfd_create(const char *, unsigned int);",
    "int ftruncate(int, long);",
    "uint32_t SDL_GetWindowProperties(void *);",
    "void *SDL_GetPointerProperty(uint32_t, const char *, void *);",
    "struct wl_interface { const char *name; int version, method_count; const void *methods; int event_count; const void *events; };",
    "extern const struct wl_interface wl_registry_interface, wl_shm_interface, wl_shm_pool_interface, wl_buffer_interface, wl_callback_interface;",
    "void *wl_display_create_queue(void *);",
    "int wl_display_roundtrip_queue(void *, void *);",
    "int wl_display_flush(void *);",
    "void *wl_proxy_create_wrapper(void *);",
    "void wl_proxy_wrapper_destroy(void *);",
    "void wl_proxy_set_queue(void *, void *);",
    "int wl_proxy_add_listener(void *, void (**)(void), void *);",
    "void wl_proxy_destroy(void *);",
    "void *wl_proxy_marshal_flags(void *, uint32_t, const void *, uint32_t, uint32_t, ...);",
} do
    -- KOReader may have declared some of them already.
    pcall(ffi.cdef, declaration)
end

local WL = ffi.load("libwayland-client.so.0")
local NEW, DESTROY, XRGB = ffi.cast("void *", nil), 1, 1
local int, uint = ffi.typeof("int32_t"), ffi.typeof("uint32_t")

local Window = {}

-- What the compositor tells us. The two functions live as long as the program.
local shm_name, on_screen
local heard = {
    ffi.cast("void (*)(void *, void *, uint32_t, const char *, uint32_t)", function(_, _, name, interface)
        if ffi.string(interface) == "wl_shm" then shm_name = name end
    end),
    ffi.cast("void (*)(void *, void *, uint32_t)", function() end),
    ffi.cast("void (*)(void *, void *, uint32_t)", function() on_screen = true end),
}
local registry_listener = ffi.new("void (*[2])(void)", ffi.cast("void (*)(void)", heard[1]), ffi.cast("void (*)(void)", heard[2]))
local frame_listener = ffi.new("void (*[1])(void)", ffi.cast("void (*)(void)", heard[3]))

--- For SDL's window `window`; `sdl` is SDL's library.
function Window:open(sdl, window)
    local props = sdl.SDL_GetWindowProperties(window)
    self.display = sdl.SDL_GetPointerProperty(props, "SDL.window.wayland.display", nil)
    local surface = sdl.SDL_GetPointerProperty(props, "SDL.window.wayland.surface", nil)
    assert(self.display ~= nil and surface ~= nil, "KOReader's window is not a Wayland one")
    -- A queue of our own: SDL reads the rest.
    self.queue = WL.wl_display_create_queue(self.display)
    local display = WL.wl_proxy_create_wrapper(self.display)
    WL.wl_proxy_set_queue(display, self.queue)
    self.surface = WL.wl_proxy_create_wrapper(surface)
    WL.wl_proxy_set_queue(self.surface, self.queue)
    local registry = WL.wl_proxy_marshal_flags(display, 1, WL.wl_registry_interface, 1, 0, NEW)
    WL.wl_proxy_wrapper_destroy(display)
    WL.wl_proxy_add_listener(registry, registry_listener, nil)
    WL.wl_display_roundtrip_queue(self.display, self.queue)
    self.shm = WL.wl_proxy_marshal_flags(registry, 0, WL.wl_shm_interface, 1, 0, uint(shm_name), WL.wl_shm_interface.name, uint(1), NEW)
    WL.wl_proxy_destroy(registry)
    return self
end

--- Memory for a picture of this size, four bytes a pixel, in place of the one before: its address and the
-- bytes from line to line.
-- shortcut: one buffer, written while the compositor may still read it. A half-drawn area can be seen for a
-- moment, never stay: each change is handed over after it is made. Take two and wait for the release if it shows.
function Window:resize(w, h)
    local stride, size = w * 4, w * h * 4
    if self.buffer then
        WL.wl_proxy_marshal_flags(self.buffer, 0, nil, 1, DESTROY)
        C.munmap(self.memory, self.size)
    end
    local fd = C.memfd_create("koreader", 1) -- closed in programs it starts
    assert(fd >= 0 and C.ftruncate(fd, size) == 0, "no memory for the picture")
    self.memory, self.size = C.mmap(nil, size, bit.bor(C.PROT_READ, C.PROT_WRITE), C.MAP_SHARED, fd, 0), size
    assert(self.memory ~= ffi.cast("void *", -1), "no memory for the picture")
    local pool = WL.wl_proxy_marshal_flags(self.shm, 0, WL.wl_shm_pool_interface, 1, 0, NEW, int(fd), int(size))
    self.buffer = WL.wl_proxy_marshal_flags(pool, 0, WL.wl_buffer_interface, 1, 0, NEW, int(0), int(w), int(h), int(stride), uint(XRGB))
    WL.wl_proxy_marshal_flags(pool, 1, nil, 1, DESTROY)
    WL.wl_display_flush(self.display)
    C.close(fd)
    return self.memory, stride
end

--- Hands the picture over; only this part of it has changed.
function Window:show(x, y, w, h)
    on_screen = false
    if self.frame then WL.wl_proxy_destroy(self.frame) end
    self.frame = WL.wl_proxy_marshal_flags(self.surface, 3, WL.wl_callback_interface, 1, 0, NEW)
    WL.wl_proxy_add_listener(self.frame, frame_listener, nil)
    WL.wl_proxy_marshal_flags(self.surface, 1, nil, 4, 0, ffi.cast("void *", self.buffer), int(0), int(0))
    WL.wl_proxy_marshal_flags(self.surface, 9, nil, 4, 0, int(x), int(y), int(w), int(h))
    WL.wl_proxy_marshal_flags(self.surface, 6, nil, 4, 0)
    WL.wl_display_flush(self.display)
end

--- Waits until the compositor has drawn what was handed over last and given it to the screen driver; at most
-- `ms`, for a window that is covered hears nothing.
function Window:wait(ms)
    for _ = 1, ms / 2 do
        WL.wl_display_roundtrip_queue(self.display, self.queue)
        if on_screen then return true end
        util.usleep(2000)
    end
    return false
end

-- The library calls our two functions from inside these, which compiled code does not survive.
jit.off(Window.open)
jit.off(Window.wait)

return Window
