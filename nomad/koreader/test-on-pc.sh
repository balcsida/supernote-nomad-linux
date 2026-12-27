#!/bin/sh
# KOReader with our device files on an x86_64 PC (bubblewrap, network): the tablet's versions from Alpine, a
# compositor without a screen, made-up books and settings. Some 15 seconds; everything lies in a temporary folder.
# Not covered: the screen driver, the battery, touch, the side strips' own program.
set -e
here=$(dirname "$(realpath "$0")") T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
mkdir $T/root $T/work
B=https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/x86_64
f=$(curl -fsS $B/latest-releases.yaml | grep -oE 'alpine-minirootfs-[0-9.]+-x86_64.tar.gz' | head -1)
(cd $T && curl -fsSO $B/$f && curl -fsS $B/$f.sha256 | sha256sum -c --quiet && tar xzf $f -C root)
inside() {
  bwrap --unshare-user --unshare-pid --uid 0 --gid 0 --die-with-parent --clearenv --bind $T/root / --proc /proc --dev /dev \
    --tmpfs /tmp --tmpfs /run --tmpfs /dev/shm --ro-bind /etc/resolv.conf /etc/resolv.conf --bind $T/work /work \
    --ro-bind "$here" /ours --ro-bind "$here/../../../dev" /dev-scripts --setenv PATH /usr/sbin:/usr/bin:/sbin:/bin --setenv HOME /root "$@"
}
inside apk --usermode add -q --no-cache koreader sway wayland-libs-egl wtype font-dejavu pandoc-cli djvulibre zip imagemagick > /dev/null
cat > $T/work/lib.sh <<'S'
export XDG_RUNTIME_DIR=/run/user WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 LC_ALL=en_US.UTF-8
mkdir -p /run/user && chmod 700 /run/user
printf 'xwayland disable\noutput HEADLESS-1 mode 1404x1872 scale 2\ndefault_border none\nfor_window [app_id="koreader"] fullscreen enable\n' > /tmp/sway.conf
sway -c /tmp/sway.conf > /tmp/sway.log 2>&1 &
for n in $(seq 50); do [ -S /run/user/wayland-1 ] && break; sleep 0.1; done
export WAYLAND_DISPLAY=wayland-1 NOMAD_STATE=/tmp/state KO_HOME=/tmp/state/koreader KO_MULTIUSER=1 LUA_PATH="/ours/?.lua;;"
export SDL_VIDEO_DRIVER=wayland SDL_FULLSCREEN=1 SDL_RENDER_DRIVER=none SDL_APP_ID=koreader
mkdir -p $KO_HOME; cd /usr/lib/koreader
wtype -s 120000 -k F20 & # a keyboard that stays: the others come and go with each key
start() { # BOOK: runs it, back when it is open
  rm -f $NOMAD_STATE/last.txt
  ./luajit -e 'package.preload.device = function() local d = require("device/nomad/device"); d:init(); return d end' reader.lua "$1" > /tmp/ko.log 2>&1 & ko=$!
  for n in $(seq 100); do [ -e $NOMAD_STATE/last.txt ] && sleep 1.5 && return; kill -0 $ko 2> /dev/null || break; sleep 0.1; done
  echo "FAILED: $1 did not open"; tail -5 /tmp/ko.log
}
stop() { kill $ko; wait $ko || echo "FAILED: KOReader ended with $?"; }
is() { [ "$2" = "$3" ] && echo "ok: $1" || echo "FAILED: $1: '$2', not '$3'"; }
book() { printf '# One\n\nText, árvíztűrő.\n\n'; for c in 2 3 4 5; do printf '# Chapter %s\n\n' $c; for p in $(seq 14); do printf 'Paragraph %s. The quick brown fox jumps over the lazy dog until the page is full and the next begins.\n\n' $p; done; done; }
S
cat > $T/work/formats.sh <<'S'
. /work/lib.sh; cd /tmp; book > t.md; for f in docx odt fb2 html rtf epub; do pandoc -s --metadata title=T t.md -o t.$f; done; pandoc t.md -t plain -o t.txt
magick -size 700x900 gradient:white-black t.png; magick t.png t.ppm; c44 t.ppm t.djvu; zip -q t.cbz t.png; tar cf t.cbt t.png; magick t.png t.pdf; cd /usr/lib/koreader
for f in $FORMATS; do start /tmp/t.$f; stop; is "$f opens and its place is kept" "$(ls /tmp/t.sdr/metadata.$f.lua 2>&1)" /tmp/t.sdr/metadata.$f.lua; done
S
cat > $T/work/sleep.sh <<'S'
. /work/lib.sh; (cd /tmp; book > t.md; pandoc -s --metadata title=T t.md -o t.epub)
# Saved only when closed and on sleep, as KOReader offers it.
echo 'return { ["home_dir"] = "/tmp", ["auto_save_settings_interval_minutes"] = false }' > $KO_HOME/settings.reader.lua
M=/tmp/t.sdr/metadata.epub.lua; place() { grep -oE '"percent_finished"\] = [0-9.]*' $M 2> /dev/null; }
start /tmp/t.epub; for n in 1 2 3; do wtype -k F14; sleep 0.4; done # the strip's "next page"
rm -f $M; wtype -k XF86Sleep; sleep 0.15; asleep=$(place); is "the place is kept 150 ms after the word that the tablet sleeps" "${asleep:+kept}" kept
kill -STOP $ko; sleep 1; kill -CONT $ko; wtype -k XF86WakeUp; sleep 0.4; kill -9 $ko; wait $ko 2> /dev/null # the battery ran out
start /tmp/t.epub; stop; is "it opens there again" "$(place)" "$asleep"
S
cat > $T/work/import.sh <<'S'
. /work/lib.sh; A=/tmp/media/0/koreader; mkdir -p $A/settings /tmp/media/0/Document; (cd /tmp; book > t.md; pandoc -s --metadata title=T t.md -o /tmp/media/0/Document/t.epub)
cat > $A/settings.reader.lua <<L
return { ["home_dir"] = "/storage/emulated/0/Books", ["lastfile"] = "/sdcard/x.epub", ["android_screen_timeout"] = 5, ["color_rendering"] = true, ["screen_dpi"] = 300,
  ["copt_font_size"] = 30, ["last_migration_date"] = $DATE, ["folder_shortcuts"] = { ["/sdcard/Books"] = { ["time"] = 1 }, ["/data/x"] = { ["time"] = 2 } }, ["kosync"] = { ["username"] = "made-up" } }
L
echo 'return { ["gesture_fm"] = { ["tap_top_left_corner"] = { ["go_to"] = true } }, ["gesture_reader"] = {} }' > $A/settings/gestures.lua
echo 'os.execute("touch /tmp/ran") return {}' > $A/settings/bad.lua
before=$(cat $A/*.lua $A/settings/* | sha256sum)
is "import" "$(./luajit /dev-scripts/koreader-from-android.lua $A $KO_HOME /tmp/media/0)" "settings taken over: 4, left behind: 5; plugins' files: 1, unreadable: 1; changed defaults: no"
is "Android's folder is as it was" "$(cat $A/*.lua $A/settings/* | sha256sum)" "$before"; is "no code of a settings file ran" "$(ls /tmp/ran 2> /dev/null)" ""
start /tmp/media/0/Document/t.epub; stop
is "only later conversions ran" "$(grep -c 'one-time migration' /tmp/ko.log)" $CONVERSIONS
is "choices, folders and account are there" "$(cat $KO_HOME/settings.reader.lua $KO_HOME/settings/*.lua | grep -cE '"copt_font_size"\] = 30|"/tmp/media/0/Books"|made-up|"home_dir"\] = "/tmp/media/0/Document"')" 4
S
cat > $T/work/look.sh <<'S'
. /work/lib.sh; mkdir $KO_HOME/patches; (cd /tmp; book > t.md; pandoc -s --metadata title=T t.md -o t.epub); O=$KO_HOME/settings.reader.lua
cat > $KO_HOME/patches/2-menu.lua <<'L' # writes down the menu that is shown
local sorter = require("ui/menusorter"); local merge = sorter.mergeAndSort
function sorter:mergeAndSort(...)
    local tree, out = merge(self, ...), io.open("/tmp/menu", "w")
    local function walk(items) for _, item in ipairs(items) do out:write(tostring(item.id), " ", tostring(item.text), "\n") if item.sub_item_table then walk(item.sub_item_table) end end end
    for _, tab in ipairs(tree) do walk(tab) end
    out:close() return tree
end
L
look() { cat > /tmp/look.lua <<'L'
local s = dofile(arg[1]); local m = s.copt_h_page_margins
print(m and m[1] or "none", s.copt_font_size, tostring(s.show_bottom_menu), tostring(s.footer.progress_style_thin), s.footer.text_font_size)
L
./luajit /tmp/look.lua $O | tr '\t' ' '; }
echo 'return { ["home_dir"] = "/tmp", ["copt_font_size"] = 30 }' > $O
# The very first start shows a notice, which takes the first key.
start /tmp/t.epub; for n in 1 2 3 4; do [ -s /tmp/menu ] || { wtype -k F16; sleep 1; }; done; stop; is "our look, but for what was chosen" "$(look)" "50 30 false true 14"
is "entries without a use are gone, the rest is there" "$(grep -cE '^(autowarmth|keep_alive|physical_buttons_setup) |NEW:' /tmp/menu) $(grep -cE '^(night_mode|screen_eink_opt|plugin_management|opening_page_location_stack) ' /tmp/menu)" "0 4"
echo 'local s = dofile(arg[1]) s.copt_h_page_margins = nil s.footer.progress_style_thin = false s.footer.progress_margin = false s.footer.container_bottom_padding = 1
package.path = "frontend/?.lua;" .. package.path local f = io.open(arg[1], "w") f:write("return ", require("dump")(s, nil, true)) f:close()' > /tmp/back.lua; ./luajit /tmp/back.lua $O
start /tmp/t.epub; stop; is "what was taken back stays so" "$(look)" "none 30 false false 14"
S
run() { inside "$@" 2> /dev/null || true; }
{ run --setenv FORMATS "docx odt fb2 html rtf epub" sh /work/formats.sh & run --setenv FORMATS "txt md cbz cbt djvu pdf" sh /work/formats.sh & run sh /work/sleep.sh & run sh /work/look.sh &
  run --setenv DATE 20260623 --setenv CONVERSIONS 0 sh /work/import.sh & run --setenv DATE 20250101 --setenv CONVERSIONS 12 sh /work/import.sh & wait; } | tee $T/result
! grep FAILED $T/result > /dev/null && [ "$(grep -c '^ok' $T/result)" = 27 ]
