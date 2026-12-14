local ok, err = pcall(function() local x = nil; return x.field end)
print(ok, tostring(err):find("index") ~= nil)
print(pcall(function() return 1 + {} end))
local t = setmetatable({}, {__index = function(_, k) return "meta:" .. k end})
print(t.missing, rawget(t, "missing"))
local s = "abc"
print(s:byte(1), string.char(65, 66), ("x"):rep(3, ","))
print(select("#", 1, 2, 3), select(2, "a", "b", "c"))
print(math.max(3, 9, 4), math.min(-1, 2), math.abs(-3.5), math.ceil(1.2), math.floor(-1.2))
print(#"hello", #({1, 2, 3}))
local n = 0
for _ = 1, 5 do n += 1 end
print("loops", n)
