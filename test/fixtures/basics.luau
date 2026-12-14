local function add(a, b)
  return a + b
end
print("sum", add(2, 3))
local t = {1, 2, 3, x = 10}
local total = 0
for i, v in ipairs(t) do
  total += v
end
print("total", total, t.x)
if total > 5 then
  print("big")
else
  print("small")
end
return total
