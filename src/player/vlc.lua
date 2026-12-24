<?vlc
-- Served by VLC to Watch Party only. VLC's own status page rounds times to whole seconds.
local input = vlc.object.input()
if _GET["open"] then
    vlc.playlist.clear()
    vlc.playlist.add({{ path = _GET["open"] }})
end
if input and _GET["time"] then vlc.var.set(input, "time", math.floor(tonumber(_GET["time"]) * 1000000)) end
if input and _GET["rate"] then vlc.var.set(input, "rate", tonumber(_GET["rate"])) end
if _GET["pause"] and vlc.playlist.status() ~= (_GET["pause"] == "1" and "paused" or "playing") then vlc.playlist.pause() end
if _GET["say"] then vlc.osd.message(_GET["say"], nil, "top-left", 3000000) end
local time, item, length, uri = -1, vlc.input.item(), -1, ""
if input then time = vlc.var.get(input, "time") / 1000000 end
if item then length = item:duration() uri = vlc.strings.encode_uri_component(item:uri()) end
print(string.format('{"state":"%s","time":%.3f,"length":%.3f,"uri":"%s"}', vlc.playlist.status(), time, length, uri))
?>
