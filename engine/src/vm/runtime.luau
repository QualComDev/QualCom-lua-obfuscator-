-- QualCom runtime: executes a packed QualCom bytecode image.
--
-- The shipped script contains only this interpreter plus one encrypted string:
-- no original source, control flow, identifiers or literals are visible.
--
-- Image layout (integers little-endian):
--
--   plain:     "QIMG" | version:u8 | seed:u32 | keyLen:u8 | key:bytes
--   encrypted: opMap:50 bytes | protos...
--
-- The encrypted body uses a xorshift32 keystream seeded per build, and every
-- canonical opcode is replaced by a build-specific byte (`opMap`).
--
--   proto := name:u8-len+bytes | nparams:u8 | flags:u8 | nregs:u8 | cap:u8
--            constCount:u16 const*
--            childCount:u16 u16*      (absolute 1-based proto index)
--            upvalCount:u8 (inStack:u8 index:u8)*
--            codeCount:u16 word*      (word = op | a<<8 | b<<16 | c<<24)
--
--   const := 0 nil | 1 false | 2 true | 3 + f64(8) | 4 + u16 len + bytes
--
-- Every instruction that carries an aux word stores its value in the `b` byte
-- of the following word.

local IMAGE = __QC_IMAGE__

local S = string
local CONCAT = table.concat
local FLOOR = math.floor
local PACK = table.pack
local UNPACK = table.unpack
local BYTE = S.byte
local CHAR = S.char
local TOSTRING = tostring
local ASSERT = assert
local EXIT = error

-- canonical opcodes (must match engine/src/vm/bc.rs)
local OP_LOADCONST = 1
local OP_LOADNIL = 2
local OP_LOADBOOL = 3
local OP_MOVE = 4
local OP_GETGLOBAL = 5
local OP_SETGLOBAL = 6
local OP_GETUPVAL = 7
local OP_SETUPVAL = 8
local OP_GETINDEX = 9
local OP_SETINDEX = 10
local OP_GETCONS = 11
local OP_SETCONS = 12
local OP_NEWTABLE = 13
local OP_CALL = 14
local OP_CALLMULTI = 15
local OP_RETURN = 16
local OP_RETURNONE = 17
local OP_JUMP = 18
local OP_JUMPIFFALSE = 19
local OP_JUMPIFTRUE = 20
local OP_ADD = 21
local OP_SUB = 22
local OP_MUL = 23
local OP_DIV = 24
local OP_IDIV = 25
local OP_MOD = 26
local OP_POW = 27
local OP_CONCAT = 28
local OP_EQ = 29
local OP_NE = 30
local OP_LT = 31
local OP_LE = 32
local OP_GT = 33
local OP_GE = 34
local OP_AND = 35
local OP_OR = 36
local OP_NOT = 37
local OP_NEG = 38
local OP_LEN = 39
local OP_CLOSURE = 40
local OP_CLOSE = 41
local OP_SETLIST = 42
local OP_GETVARARG = 43
local OP_NOP = 48
local OP_SELECT = 49
local OP_SELFGET = 50
local OP_NEWCLOSURE = 51

local OP_COUNT = 51
local MAX_DEPTH = 400
-- Globals are reached through a lookup table built once at load time, so the
-- hot `GetGlobal`/`SetGlobal` path does not re-index `_G` for every access.
local ENV = setmetatable({}, {
    __index = function(_, key)
        return _G[key]
    end,
    __newindex = function(_, key, value)
        _G[key] = value
    end,
})

-- ------------------------------------------------------------------ base64

local ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
local DECODE = {}
for i = 1, #ALPHABET do
    DECODE[BYTE(ALPHABET, i)] = i - 1
end

local function from_base64(text)
    -- unpadded alphabet: 2 chars -> 1 byte, 3 -> 2, 4 -> 3
    local out = {}
    local length = #text
    local index = 1
    while index <= length do
        local b0 = DECODE[BYTE(text, index)]
        local b1 = DECODE[BYTE(text, index + 1)]
        local b2 = DECODE[BYTE(text, index + 2)]
        local b3 = DECODE[BYTE(text, index + 3)]
        index = index + 4
        if b0 and b1 then
            local triple = b0 * 262144 + b1 * 4096 + (b2 or 0) * 64 + (b3 or 0)
            out[#out + 1] = CHAR(FLOOR(triple / 65536) % 256)
            if b2 then
                out[#out + 1] = CHAR(FLOOR(triple / 256) % 256)
            end
            if b3 then
                out[#out + 1] = CHAR(triple % 256)
            end
        end
    end
    return CONCAT(out)
end

-- ------------------------------------------------------------------ decoding

local pos
local data

local function fail(message)
    EXIT("qc: " .. message, 0)
end

local function u8()
    local value = BYTE(data, pos)
    pos = pos + 1
    return value
end

local function u16()
    local lo = BYTE(data, pos)
    local hi = BYTE(data, pos + 1)
    pos = pos + 2
    return lo + hi * 256
end

local function u32()
    local value = BYTE(data, pos)
        + BYTE(data, pos + 1) * 256
        + BYTE(data, pos + 2) * 65536
        + BYTE(data, pos + 3) * 16777216
    pos = pos + 4
    return value
end

local function u64()
    local lo = u32()
    local hi = u32()
    return lo, hi
end

local function take(length)
    local chunk = S.sub(data, pos, pos + length - 1)
    pos = pos + length
    return chunk
end

-- xorshift32 keystream, mixed with the image key so each build differs
local function decrypt(text, seed, key)
    local x = seed % 4294967296
    if x == 0 then
        x = 0x9E3779B9
    end
    local k = key
    local out = {}
    local index = 1
    local length = #text
    while index <= length do
        x = (x * 69069 + 1) % 4294967296
        local word = (x + k + length) % 4294967296
        k = (k * 65599 + 74) % 4294967296
        for shift = 0, 3 do
            local byte = BYTE(text, index + shift)
            if byte then
                -- XOR via arithmetic: Luau has no bitwise operators
                local mask = FLOOR(word / (2 ^ (shift * 8))) % 256
                out[#out + 1] = CHAR((byte - mask) % 256)
            end
        end
        index = index + 4
    end
    return CONCAT(out)
end

-- f64 from its two halves, using only exactly representable steps:
-- mantissa = hi20 * 2^32 + lo (an integer < 2^52), so no rounding occurs.
local function bits_to_number(lo, hi)
    local sign = 1
    if hi >= 2147483648 then
        sign = -1
        hi = hi - 2147483648
    end
    local exponent = FLOOR(hi / 1048576) % 2048
    local mantissa = (hi % 1048576) * 4294967296 + lo
    if exponent == 0 then
        return sign * (mantissa / 2 ^ 52) * 2 ^ -1022
    end
    return sign * (1 + mantissa / 2 ^ 52) * 2 ^ (exponent - 1023)
end

-- Mirrors `cipher_bytes` in image.rs: strings are ciphered inside the image so
-- a plaintext vocabulary never appears even after the keystream is peeled off.
local function cipher(text, key)
    local out = {}
    for i = 1, #text do
        local mixed = FLOOR(((key + i - 1) % 65536) * 1009 / 8) % 256
        out[i] = CHAR((BYTE(text, i) - mixed) % 256)
    end
    return CONCAT(out)
end

-- Mirrors `body_checksum` in image.rs. The whole computation stays below 2^29
-- before folding, so doubles reproduce it bit for bit.
local function checksum(body, seed)
    local M = 65536
    local sum = ((seed % M) * 257 + #body * 7 + 19) % M
    for i = 1, #body do
        local pivot = (BYTE(body, i) + 3) % 256
        sum = (sum * 31 + pivot + i % 251) % M
        sum = (sum + FLOOR(sum / 512) * 5) % M
    end
    return sum
end

local function load_image(encoded)
    local source = from_base64(encoded)
    data = source
    pos = 1
    ASSERT(take(4) == "QIMG", "qc: bad image")
    local version = u8()
    if version ~= 2 and version ~= 3 then
        fail("unsupported image version " .. TOSTRING(version))
    end
    local seed = u32()
    local key_len = u8()
    local key = 0
    for _ = 1, key_len do
        key = (key * 31 + u8()) % 4294967296
    end
    -- v3 images end with a 4-byte checksum over the plaintext body.
    local text = S.sub(source, pos)
    if version == 3 then
        text = S.sub(text, 1, #text - 4)
    end
    local body = decrypt(text, seed, key)
    if version == 3 then
        local at = #source - 3
        local stored = BYTE(source, at) + BYTE(source, at + 1) * 256
            + BYTE(source, at + 2) * 65536 + BYTE(source, at + 3) * 16777216
        if stored % 65536 ~= checksum(body, seed) then
            fail("image integrity check failed")
        end
    end
    data = body
    pos = 1

    -- inverse opcode map: encoded byte -> canonical opcode (1-based)
    local inverse = {}
    for canonical = 1, OP_COUNT do
        inverse[u8()] = canonical
    end
    local proto_count = u16()

    local protos = {}
    for index = 1, proto_count do
        local name_len = u8()
        local proto = {
            name = take(name_len),
            nparams = u8(),
            vararg = false,
            nregs = 0,
            consts = {},
            children = {},
            upvals = {},
            ops = {},
            a = {},
            b = {},
            c = {},
            aux = {},
        }
        local flags = u8()
        proto.vararg = flags % 2 == 1
        proto.nregs = u8()
        proto.cap = u8()

        local const_count = u16()
        for i = 1, const_count do
            local tag = u8()
            if tag == 0 then
                proto.consts[i] = nil
            elseif tag == 1 then
                proto.consts[i] = false
            elseif tag == 2 then
                proto.consts[i] = true
            elseif tag == 3 then
                local lo = u32()
                local hi = u32()
                proto.consts[i] = bits_to_number(lo, hi)
            else
                local length = u16()
                proto.consts[i] = cipher(take(length), (seed + 0x51ED) % 4294967296)
            end
        end

        local child_count = u16()
        for i = 1, child_count do
            proto.children[i] = u16()
        end

        local upval_count = u8()
        for i = 1, upval_count do
            proto.upvals[i] = { in_stack = u8() == 1, index = u8() }
        end

        local code_count = u16()
        local ops, A, B, C, aux = proto.ops, proto.a, proto.b, proto.c, proto.aux
        for i = 1, code_count do
            -- five bytes per instruction: opcode, a, b, c, aux
            local op = inverse[u8()]
            if op == nil then
                fail("corrupt image")
            end
            ops[i] = op
            A[i] = u8()
            B[i] = u8()
            C[i] = u8()
            aux[i] = u8()
            if op == OP_JUMP or op == OP_JUMPIFFALSE or op == OP_JUMPIFTRUE then
                -- stored as an absolute 0-based instruction index
                C[i] = B[i] + C[i] * 256
            end
        end
        protos[index] = proto
    end
    return protos
end

-- --------------------------------------------------------------- interpreter

local protos
local depth = 0

-- Upvalue cells: `{v = value}` shared between a frame register and every
-- closure that captured it, exactly like Lua's open/closed upvalues.

local function find_cell(frame, slot)
    local open = frame.open
    for i = 1, #open do
        local entry = open[i]
        if entry[1] == slot then
            return entry[2]
        end
    end
    local cell = { v = frame.r[slot] }
    open[#open + 1] = { slot, cell }
    return cell
end

-- `frame.open` is only populated once a closure captures a register, and stays
-- empty for the many functions that never do. The guard keeps the common case
-- down to one table read instead of a loop.
local function sync_cell(frame, slot, value)
    local open = frame.open
    if #open == 0 then
        return
    end
    for i = 1, #open do
        local entry = open[i]
        if entry[1] == slot then
            entry[2].v = value
            return
        end
    end
end

local function close_cells(frame, from)
    local open = frame.open
    local kept = {}
    for i = 1, #open do
        local entry = open[i]
        if entry[1] >= from then
            entry[2].v = frame.r[entry[1]]
        else
            kept[#kept + 1] = entry
        end
    end
    frame.open = kept
end

local function dispatch(proto, ups, ...)
    depth = depth + 1
    if depth > MAX_DEPTH then
        depth = depth - 1
        fail("stack overflow")
    end

    -- `PACK(...)` allocates a table on every call; the recursive VM call
    -- itself already boxes the variadic list, so only capture it when the
    -- prototype can observe extra arguments.
    local varargs = {}
    local regs = {}
    local nparams = proto.nparams
    if proto.vararg then
        local args = PACK(...)
        for i = 1, args.n do
            if i <= nparams then
                regs[i] = args[i]
            else
                varargs[#varargs + 1] = args[i]
            end
        end
    elseif nparams == 1 then
        -- No `PACK` for the ordinary fixed-arity call: the VM call already
        -- carries the arguments as variadic values.
        regs[1] = ...
    elseif nparams == 2 then
        regs[1], regs[2] = ...
    elseif nparams == 3 then
        regs[1], regs[2], regs[3] = ...
    else
        local args = PACK(...)
        for i = 1, nparams do
            regs[i] = args[i]
        end
    end

    local ops, A, B, C, consts, children, aux = proto.ops, proto.a, proto.b, proto.c, proto.consts, proto.children, proto.aux
    local frame = { r = regs, open = {} }
    local nregs = proto.nregs
    -- Registers above `cap` belong to the control-flow dispatcher. Every
    -- top-relative instruction is bounded by `cap`, so the hidden registers
    -- never show up in a call, return, setlist or vararg window.
    local cap = proto.cap
    local top = cap
    local pc = 1
    local result

    while true do
        local op = ops[pc]
        if op == nil then
            result = {}
            break
        end
        -- One table read per operand instead of two: the bodies index registers
        -- with `a1` and only a couple of paths need the raw zero-based `a`.
        local a1 = A[pc] + 1
        local b = B[pc]
        local c = C[pc]

        if op == OP_LOADCONST then
            local value = consts[b + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_MOVE then
            local value = regs[b + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_EQ then
            local value = regs[b + 1] == regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_JUMPIFFALSE then
            -- `c` already holds the absolute target index.
            if not regs[a1] then
                pc = c + 1
            else
                pc = pc + 1
            end
        elseif op == OP_JUMP then
            -- `c` already holds the absolute target index.
            pc = c + 1
        elseif op == OP_LOADNIL then
            regs[a1] = nil
            sync_cell(frame, a1, nil)
            pc = pc + 1
        elseif op == OP_ADD then
            local value = regs[b + 1] + regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_SUB then
            local value = regs[b + 1] - regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_CALL or op == OP_CALLMULTI then
            local nresults = aux[pc]
            local callee = regs[b + 1]
            local arg_end
            if c == 255 then
                arg_end = (top > b + 1) and top or (b + 1)
            else
                arg_end = b + 1 + c
            end
            local call_args = {}
            local arg_count = arg_end - (b + 1)
            for i = 1, arg_count do
                call_args[i] = regs[b + 1 + i]
            end
            local results = PACK(callee(UNPACK(call_args, 1, arg_count)))
            -- a callee may have written through an open upvalue: pull the cell
            -- values back into this frame's registers
            local open = frame.open
            for i = 1, #open do
                local entry = open[i]
                regs[entry[1]] = entry[2].v
            end
            local placed = nresults
            if op == OP_CALLMULTI or c == 255 or nresults == 255 then
                placed = results.n
            end
            for i = 1, placed do
                regs[b + i] = results[i]
            end
            for i = placed + 1, results.n do
                regs[b + i] = nil
            end
            top = b + placed
            pc = pc + 1
        elseif op == OP_GETGLOBAL then
            local value = ENV[consts[b + 1]]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_SETCONS then
            regs[b + 1][consts[c + 1]] = regs[a1]
            pc = pc + 1
        elseif op == OP_GETCONS then
            local value = regs[b + 1][consts[c + 1]]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_LOADBOOL then
            local value = b ~= 0
            regs[a1] = value
            sync_cell(frame, a1, value)
            pc = pc + 1
        elseif op == OP_SETGLOBAL then
            ENV[consts[b + 1]] = regs[a1]
            pc = pc + 1
        elseif op == OP_GETUPVAL then
            local value = ups[b + 1].v
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_SETUPVAL then
            ups[b + 1].v = regs[a1]
            pc = pc + 1
        elseif op == OP_GETINDEX then
            local value = regs[b + 1][regs[c + 1]]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_SETINDEX then
            regs[b + 1][regs[c + 1]] = regs[a1]
            pc = pc + 1
        elseif op == OP_NEWTABLE then
            local value = {}
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_SELFGET then
            local object = regs[b + 1]
            local method = object[consts[c + 1]]
            regs[a1] = method
            regs[a1 + 1] = object
            sync_cell(frame, a1, method)
            sync_cell(frame, a1 + 1, object)
            top = cap
            pc = pc + 1
        elseif op == OP_MUL then
            local value = regs[b + 1] * regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_DIV then
            local value = regs[b + 1] / regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_IDIV then
            local value = regs[b + 1] // regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_MOD then
            local value = regs[b + 1] % regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_POW then
            local value = regs[b + 1] ^ regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_CONCAT then
            local value = regs[b + 1] .. regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_NE then
            local value = regs[b + 1] ~= regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_LT then
            local value = regs[b + 1] < regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_LE then
            local value = regs[b + 1] <= regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_GT then
            local value = regs[b + 1] > regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_GE then
            local value = regs[b + 1] >= regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_AND then
            local left = regs[b + 1]
            local value = left and regs[c + 1] or left
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_OR then
            local left = regs[b + 1]
            local value = left or regs[c + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_NOT then
            local value = not regs[b + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_NEG then
            local value = -regs[b + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_LEN then
            local value = #regs[b + 1]
            regs[a1] = value
            sync_cell(frame, a1, value)
            top = cap
            pc = pc + 1
        elseif op == OP_SELECT then
            local value = regs[a1]
            if regs[b + 1] then
                value = regs[c + 1]
            end
            regs[a1] = value
            sync_cell(frame, a1, value)
            pc = pc + 1
        elseif op == OP_JUMPIFTRUE then
            -- `c` already holds the absolute target index.
            if regs[a1] then
                pc = c + 1
            else
                pc = pc + 1
            end
        elseif op == OP_RETURN then
            -- `a1` is 1-based, so the window is `regs[a1 .. a1 + count - 1]`.
            local count = b
            if count == 255 then
                count = top - a1 + 1
            end
            close_cells(frame, 1)
            result = {}
            for i = 1, count do
                result[i] = regs[a1 + i - 1]
            end
            break
        elseif op == OP_RETURNONE then
            close_cells(frame, 1)
            result = { regs[a1] }
            break
        elseif op == OP_CLOSURE then
            local child = protos[children[b + 1] + 1]
            local upvals = {}
            local descs = child.upvals
            for i = 1, #descs do
                local desc = descs[i]
                if desc.in_stack then
                    upvals[i] = find_cell(frame, desc.index + 1)
                else
                    upvals[i] = ups[desc.index + 1]
                end
            end
            local closure = function(...)
                return dispatch(child, upvals, ...)
            end
            regs[a1] = closure
            sync_cell(frame, a1, closure)
            top = cap
            pc = pc + 1
        elseif op == OP_NEWCLOSURE then
            local child = protos[aux[pc] + 1]
            local upvals = {}
            local descs = child.upvals
            for i = 1, #descs do
                local desc = descs[i]
                if desc.in_stack then
                    upvals[i] = find_cell(frame, desc.index + 1)
                else
                    upvals[i] = ups[desc.index + 1]
                end
            end
            local closure = function(...)
                return dispatch(child, upvals, ...)
            end
            regs[a1] = closure
            sync_cell(frame, a1, closure)
            top = cap
            pc = pc + 1
        elseif op == OP_CLOSE then
            close_cells(frame, a1)
            pc = pc + 1
        elseif op == OP_SETLIST then
            local offset = aux[pc]
            local target = regs[a1]
            local count = c
            if count == 255 then
                count = top - b
            end
            for i = 1, count do
                target[offset + i] = regs[b + i]
            end
            pc = pc + 1
        elseif op == OP_GETVARARG then
            local count = b
            if count == 255 then
                count = #varargs - c
            end
            local base = a1
            for i = 1, count do
                regs[base + i - 1] = varargs[c + i]
            end
            if b == 255 then
                top = base + count - 1
            end
            pc = pc + 1
        elseif op == OP_NOP then
            pc = pc + 1
        else
            fail("unsupported opcode " .. TOSTRING(op - 1))
        end
    end

    depth = depth - 1
    return UNPACK(result, 1, #result)
end

-- Packaging hooks (stage 4). `__QC_STAMP__` becomes a per-build constant, and
-- the guards are opaque predicates: they are always true for a genuine build,
-- but they make the module harder to patch by hand because the value they test
-- is folded in at build time.
local STAMP = __QC_STAMP__
-- Folded with only small products: a double cannot hold `stamp * 2^31` exactly.
local GUARD = ((STAMP % 65536) * 7919 + (FLOOR(STAMP / 65536) % 65536) * 31 + 12345) % 4294967296
if GUARD ~= __QC_GUARD__ then
    EXIT("qc: runtime changed")
end

protos = load_image(IMAGE)
if #protos < 1 then
    EXIT("qc: empty image")
end
return dispatch(protos[1], {})
