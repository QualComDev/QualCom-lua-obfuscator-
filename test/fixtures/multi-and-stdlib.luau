local function multi() return 1, 2, 3 end
print(multi())
print((multi()))
local a, b, c = multi()
print(a, b, c)
local t = {multi()}
print(#t, t[1], t[3])
local function sum(...)
  local s = 0
  for _, v in ipairs({...}) do s += v end
  return s
end
print(sum(1, 2, 3, 4))
local obj = setmetatable({}, {__index = function(_, k) return k .. "!" end})
print(obj.foo)
local ok, e = pcall(function() error("boom") end)
print(ok, tostring(e):match("boom") ~= nil)
local arr = {5, 2, 9, 1}
table.sort(arr)
print(table.concat(arr, ","))
print(string.format("%d %s %.2f", 7, "x", 1.5))
print(("hello world"):upper():sub(1, 5))
local counter = 0
local function inc() counter += 1; return counter end
inc() inc()
print(counter)
for i = 10, 1, -3 do io = i end
print(io)
