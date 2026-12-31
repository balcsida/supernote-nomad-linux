-- Compares places in a book with KOReader's own engine (see the test `against_koreader`). Run in KOReader's folder:
--     ./luajit against-koreader.lua BOOK.epub WORDS PAGES
-- WORDS (from the test) has on each line a place, the place where the word there ends, and the word: what the
-- engine has between the two is compared. PAGES is written for the test: where each page begins, and its first words.
require("setupkoenv")
local cre = require("libs/libkoreader-cre")
local book, words, pages = arg[1], arg[2], arg[3]
cre.initHyphDict("./data/hyph/")
cre.registerFont("./fonts/noto/NotoSans-Regular.ttf")
local doc = cre.newDocView(1404, 1872, 1)
doc:setIntProperty("crengine.render.requested_dom_version", cre.getLatestDomVersion())
doc:setStyleSheet("./data/epub.css", "")
assert(doc:loadDocument(book), "it does not open")
doc:renderDocument()
local all, wrong = 0, 0
for line in io.lines(words) do
    local from, to, word = line:match("^(.-)\t(.-)\t(.*)$")
    local found = doc:getTextFromXPointers(from, to)
    all = all + 1
    -- A word that goes on in another element ("<b>T</b>HE") ends beyond this text: its beginning has to do.
    local node, last = to:match("^(.*)%.(%d+)$")
    local first = tonumber(from:match("%.(%d+)$"))
    while not found and tonumber(last) > first + 1 do
        last = last - 1
        found = doc:getTextFromXPointers(from, node .. "." .. last)
        if found then word = word:sub(1, #found) end
    end
    found = found or "nothing"
    if found:gsub("\194\160", " ") ~= word then
        wrong = wrong + 1
        if wrong <= 8 then print(from, "ours: " .. word, "KOReader: " .. found:sub(1, 60)) end
    end
end
local out = io.open(pages, "w")
for page = 1, doc:getPages() do
    local from, to = doc:getPageXPointer(page), page < doc:getPages() and doc:getPageXPointer(page + 1)
    local text = from and to and doc:getTextFromXPointers(from, to) or ""
    out:write(from or "", "\t", (text:sub(1, 200):gsub("%s+", " ")), "\n")
end
out:close()
print(("%s: %d of %d words are elsewhere in KOReader, %d pages"):format(book:match("[^/]*$"), wrong, all, doc:getPages()))
os.exit(0, false)
