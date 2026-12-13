local counter = 0
local function inc() counter += 1 return counter end
print(inc(), inc(), counter)
