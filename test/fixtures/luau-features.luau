local x: number = 5
local t = {1, 2, 3, name = "test", [5] = true}
x += 3
for i, v in ipairs(t) do
  print(i, v)
end
if x > 5 then print("big") elseif x == 5 then print("five") else print("small") end
local function fact(n: number): number
  if n <= 1 then return 1 end
  return n * fact(n - 1)
end
print(fact(5), `result ${x} ok`)
function t:method(a, ...)
  local s = self.name .. a
  return s
end
local y = t:method("-x")
print(y, #t, t[5])
local acc = 0
for i = 1, 10 do acc += i end
print("acc", acc)
local k = 0
while k < 3 do k += 1 end
print("k", k)
repeat k -= 1 until k <= 0
print("k2", k, 2^10, 7 // 2, 7 % 3, -5 % 3)
local s = "abc"
print(#s, s .. "d", string.upper(s), math.floor(3.7), tostring(1/3))
return acc
