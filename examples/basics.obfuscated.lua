local _a = "UUlNRwNwypq+CHCFL33pTWtZvLt3vK78lKwNXMxfIoUcMQ0HgVguQIPJ1cWtAZ04yQ0SfEJ3upBNeGcWeYj3hG8S/ugY3sXCOJiOg9cK5+m1vsUThGO18m6zvkTI0q9eIargYfQYXfkS4zYloe0+s2WQ/FGBFAiOxqeyAW/Cq66zRNgSfJv1EjT47ps7w5ncyxYiWqhi5b96LCjwXgtiCdPY0ICNhs1zXahZ8a928MA7PJrvxh753B/1IpubuDqPj5vI5isSZXJQhF5eCAkiAEOFZOlwl7oxVrlaMR+gjwlzdMNbrzq98RZFVm2sJZs6gti72Q1MKXoK0D2jgNrn27zguGt3B1bXESzOJk6NAaA9xny45NRBx4MI2Y5zVcRikFuw8ogMFQ45n4ZIgV1aIO2V2fdNr1xjGUAqdLwll3rCzqnUKzyZS7iYPrh1hsta0iZEd+4egOSV/1JInk51GbISzkxSMh1IRyT2HgKH/XGso8ndhFC3mqyBch+TPEf5" .. "84eZJdUIxNtJMMBcskpTAFvcNB0sv6HfBU6tXR29R3CtF5CC5JNNwC0qZyMZr7E2yO3SJ/ADuUe0t+JaHZoByUFpi7bg7fJasJ8eqA8zA4ceoyXRjZ7fuF4RI8/7z8+a4b+AHwyriwGZrOWNSLONWbxbnSbHhenmRVRTmvapqsaRfqB/qOYVGPuyjk6af7YIFzgUgnEAJDvJd4rED6d/JY/ncqYIabGz7VRuhS3OC/P6F5JHEmkbA3w/w7ZAun/xbH1orobSRZQCqv64o69qcg+nLjV0KTHGNV/6xRqMMIRNRWbvOtYL/aMRtgZE8rvwtzWEEerjV3gdIzutS20HbBhIWMGWI4NTMG99Efb9QM12SPT8Fc1hxHNXbUzvZe2iMNFZ6H0UDfkc7yZN6j15bVNde7YxCKceGFuirlRjt8S0a00+dpWtCMSeDGacjMMakSjkeLKUoLuT1dotLHa3U4smQKyA+j0ziDKq3fVwKkb8ZGkoPz6pQTlkEjBZe2hx" .. "qXNHDOfh59cbGU6tcpxzPWak1BjdQs9+NPxTansvP6hatjcft8JwIXjvBprfRAuAslNMV+YnypwW5oK7zX2WOzyCKOw6oC2iW5C+ohG6I1lsm8m6yPP3EiNI2QNxMO/euTMgTVjeoqH4HXxdn2WgL76oPDuX1gnyCMjzIn0bzVDKiCojTQg1iq2ILvEgKtNgT464TcweImsVYyoYaHafcTDqAAA"
local _b = string
local _c = table.concat
local _d = math.floor
local _e = table.pack
local _f = table.unpack
local _g = _b.byte
local _h = _b.char
local _i = tostring
local _j = assert
local _k = error
local _l = 1
local _m = 2
local _n = 3
local _o = 4
local _p = 5
local _q = 6
local _r = 7
local _s = 8
local _t = 9
local _u = 10
local _v = 11
local _w = 12
local _x = 13
local _y = 14
local _z = 15
local _aa = 16
local _ab = 17
local _ac = 18
local _ad = 19
local _ae = 20
local _af = 21
local _ag = 22
local _ah = 23
local _ai = 24
local _aj = 25
local _ak = 26
local _al = 27
local _am = 28
local _an = 29
local _ao = 30
local _ap = 31
local _aq = 32
local _ar = 33
local _as = 34
local _at = 35
local _au = 36
local _av = 37
local _aw = 38
local _ax = 39
local _ay = 40
local _az = 41
local _ba = 42
local _bb = 43
local _bc = 48
local _bd = 49
local _be = 50
local _bf = 51
local _bg = 51
local _bh = 400
local _bi = setmetatable({}, {
__index = function(_bj, _bk)
return _G[_bk]
end,
__newindex = function(_bj, _bk, _bl)
_G[_bk] = _bl
end,
})
local _bm = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
local _bn = {}
for _bo = 1, #_bm do
_bn[_g(_bm, _bo)] = _bo - 1
end
local function _bp(_bq)
local _br = {}
local _bs = #_bq
local _bt = 1
while _bt <= _bs do
local _bu = _bn[_g(_bq, _bt)]
local _bv = _bn[_g(_bq, _bt + 1)]
local _bw = _bn[_g(_bq, _bt + 2)]
local _bx = _bn[_g(_bq, _bt + 3)]
_bt = _bt + 4
if _bu and _bv then
local _by = _bu * 262144 + _bv * 4096 + (_bw or 0) * 64 + (_bx or 0)
_br[#_br + 1] = _h(_d(_by / 65536) % 256)
if _bw then
_br[#_br + 1] = _h(_d(_by / 256) % 256)
end
if _bx then
_br[#_br + 1] = _h(_by % 256)
end
end
end
return _c(_br)
end
local _bz
local _ca
local function _cb(_cc)
_k("qc: " .. _cc, 0)
end
local function _cd()
local _bl = _g(_ca, _bz)
_bz = _bz + 1
return _bl
end
local function _ce()
local _cf = _g(_ca, _bz)
local _cg = _g(_ca, _bz + 1)
_bz = _bz + 2
return _cf + _cg * 256
end
local function _ch()
local _bl = _g(_ca, _bz)
+ _g(_ca, _bz + 1) * 256
+ _g(_ca, _bz + 2) * 65536
+ _g(_ca, _bz + 3) * 16777216
_bz = _bz + 4
return _bl
end
local function _ci()
local _cf = _ch()
local _cg = _ch()
return _cf, _cg
end
local function _cj(_bs)
local _ck = _b.sub(_ca, _bz, _bz + _bs - 1)
_bz = _bz + _bs
return _ck
end
local function _cl(_bq, _cm, _bk)
local _cn = _cm % 4294967296
if _cn == 0 then
_cn = 0x9E3779B9
end
local _co = _bk
local _br = {}
local _bt = 1
local _bs = #_bq
while _bt <= _bs do
_cn = (_cn * 69069 + 1) % 4294967296
local _cp = (_cn + _co + _bs) % 4294967296
_co = (_co * 65599 + 74) % 4294967296
for _cq = 0, 3 do
local _cr = _g(_bq, _bt + _cq)
if _cr then
local _cs = _d(_cp / (2 ^ (_cq * 8))) % 256
_br[#_br + 1] = _h((_cr - _cs) % 256)
end
end
_bt = _bt + 4
end
return _c(_br)
end
local function _ct(_cf, _cg)
local _cu = 1
if _cg >= 2147483648 then
_cu = -1
_cg = _cg - 2147483648
end
local _cv = _d(_cg / 1048576) % 2048
local _cw = (_cg % 1048576) * 4294967296 + _cf
if _cv == 0 then
return _cu * (_cw / 2 ^ 52) * 2 ^ -1022
end
return _cu * (1 + _cw / 2 ^ 52) * 2 ^ (_cv - 1023)
end
local function _cx(_bq, _bk)
local _br = {}
for _bo = 1, #_bq do
local _cy = _d(((_bk + _bo - 1) % 65536) * 1009 / 8) % 256
_br[_bo] = _h((_g(_bq, _bo) - _cy) % 256)
end
return _c(_br)
end
local function _cz(_da, _cm)
local _db = 65536
local _dc = ((_cm % _db) * 257 + #_da * 7 + 19) % _db
for _bo = 1, #_da do
local _dd = (_g(_da, _bo) + 3) % 256
_dc = (_dc * 31 + _dd + _bo % 251) % _db
_dc = (_dc + _d(_dc / 512) * 5) % _db
end
return _dc
end
local function _de(_df)
local _dg = _bp(_df)
_ca = _dg
_bz = 1
_j(_cj(4) == "QIMG", "qc: bad image")
local _dh = _cd()
if _dh ~= 2 and _dh ~= 3 then
_cb("unsupported image version " .. _i(_dh))
end
local _cm = _ch()
local _di = _cd()
local _bk = 0
for _bj = 1, _di do
_bk = (_bk * 31 + _cd()) % 4294967296
end
local _bq = _b.sub(_dg, _bz)
if _dh == 3 then
_bq = _b.sub(_bq, 1, #_bq - 4)
end
local _da = _cl(_bq, _cm, _bk)
if _dh == 3 then
local _dj = #_dg - 3
local _dk = _g(_dg, _dj) + _g(_dg, _dj + 1) * 256
+ _g(_dg, _dj + 2) * 65536 + _g(_dg, _dj + 3) * 16777216
if _dk % 65536 ~= _cz(_da, _cm) then
_cb("image integrity check failed")
end
end
_ca = _da
_bz = 1
local _dl = {}
for _dm = 1, _bg do
_dl[_cd()] = _dm
end
local _dn = _ce()
local _do = {}
for _bt = 1, _dn do
local _dp = _cd()
local _dq = {
name = _cj(_dp),
nparams = _cd(),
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
local _dr = _cd()
_dq.vararg = _dr % 2 == 1
_dq.nregs = _cd()
_dq.cap = _cd()
local _ds = _ce()
for _bo = 1, _ds do
local _dt = _cd()
if _dt == 0 then
_dq.consts[_bo] = nil
elseif _dt == 1 then
_dq.consts[_bo] = false
elseif _dt == 2 then
_dq.consts[_bo] = true
elseif _dt == 3 then
local _cf = _ch()
local _cg = _ch()
_dq.consts[_bo] = _ct(_cf, _cg)
else
local _bs = _ce()
_dq.consts[_bo] = _cx(_cj(_bs), (_cm + 0x51ED) % 4294967296)
end
end
local _du = _ce()
for _bo = 1, _du do
_dq.children[_bo] = _ce()
end
local _dv = _cd()
for _bo = 1, _dv do
_dq.upvals[_bo] = { in_stack = _cd() == 1, index = _cd() }
end
local _dw = _ce()
local _dx, _dy, _dz, _ea, _eb = _dq.ops, _dq.a, _dq.b, _dq.c, _dq.aux
for _bo = 1, _dw do
local _ec = _dl[_cd()]
if _ec == nil then
_cb("corrupt image")
end
_dx[_bo] = _ec
_dy[_bo] = _cd()
_dz[_bo] = _cd()
_ea[_bo] = _cd()
_eb[_bo] = _cd()
if _ec == _ac or _ec == _ad or _ec == _ae then
_ea[_bo] = _dz[_bo] + _ea[_bo] * 256
end
end
_do[_bt] = _dq
end
return _do
end
local _do
local _ed = 0
local function _ee(_ef, _eg)
local _eh = _ef.open
for _bo = 1, #_eh do
local _ei = _eh[_bo]
if _ei[1] == _eg then
return _ei[2]
end
end
local _ej = { v = _ef.r[_eg] }
_eh[#_eh + 1] = { _eg, _ej }
return _ej
end
local function _ek(_ef, _eg, _bl)
local _eh = _ef.open
if #_eh == 0 then
return
end
for _bo = 1, #_eh do
local _ei = _eh[_bo]
if _ei[1] == _eg then
_ei[2].v = _bl
return
end
end
end
local function _el(_ef, _em)
local _eh = _ef.open
local _en = {}
for _bo = 1, #_eh do
local _ei = _eh[_bo]
if _ei[1] >= _em then
_ei[2].v = _ef.r[_ei[1]]
else
_en[#_en + 1] = _ei
end
end
_ef.open = _en
end
local function _eo(_dq, _ep, ...)
_ed = _ed + 1
if _ed > _bh then
_ed = _ed - 1
_cb("stack overflow")
end
local _eq = {}
local _er = {}
local _es = _dq.nparams
if _dq.vararg then
local _et = _e(...)
for _bo = 1, _et.n do
if _bo <= _es then
_er[_bo] = _et[_bo]
else
_eq[#_eq + 1] = _et[_bo]
end
end
elseif _es == 1 then
_er[1] = ...
elseif _es == 2 then
_er[1], _er[2] = ...
elseif _es == 3 then
_er[1], _er[2], _er[3] = ...
else
local _et = _e(...)
for _bo = 1, _es do
_er[_bo] = _et[_bo]
end
end
local _dx, _dy, _dz, _ea, _eu, _ev, _eb = _dq.ops, _dq.a, _dq.b, _dq.c, _dq.consts, _dq.children, _dq.aux
local _ef = { r = _er, open = {} }
local _ew = _dq.nregs
local _ex = _dq.cap
local _ey = _ex
local _ez = 1
local _fa
while true do
local _ec = _dx[_ez]
if _ec == nil then
_fa = {}
break
end
local _fb = _dy[_ez]
local _fc = _dz[_ez]
local _fd = _ea[_ez]
local _fe = _fb + 1
if _ec == _l then
local _bl = _eu[_fc + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _o then
local _bl = _er[_fc + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _m then
_er[_fe] = nil
_ek(_ef, _fe, nil)
_ez = _ez + 1
elseif _ec == _n then
local _bl = _fc ~= 0
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ez = _ez + 1
elseif _ec == _p then
local _bl = _bi[_eu[_fc + 1]]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _q then
_bi[_eu[_fc + 1]] = _er[_fe]
_ez = _ez + 1
elseif _ec == _r then
local _bl = _ep[_fc + 1].v
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _s then
_ep[_fc + 1].v = _er[_fe]
_ez = _ez + 1
elseif _ec == _t then
local _bl = _er[_fc + 1][_er[_fd + 1]]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _v then
local _bl = _er[_fc + 1][_eu[_fd + 1]]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _u then
_er[_fc + 1][_er[_fd + 1]] = _er[_fe]
_ez = _ez + 1
elseif _ec == _w then
_er[_fc + 1][_eu[_fd + 1]] = _er[_fe]
_ez = _ez + 1
elseif _ec == _x then
local _bl = {}
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _be then
local _ff = _er[_fc + 1]
local _fg = _ff[_eu[_fd + 1]]
_er[_fe] = _fg
_er[_fe + 1] = _ff
_ek(_ef, _fe, _fg)
_ek(_ef, _fe + 1, _ff)
_ey = _ex
_ez = _ez + 1
elseif _ec == _af then
local _bl = _er[_fc + 1] + _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _ag then
local _bl = _er[_fc + 1] - _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _ah then
local _bl = _er[_fc + 1] * _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _ai then
local _bl = _er[_fc + 1] / _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _aj then
local _bl = _er[_fc + 1] // _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _ak then
local _bl = _er[_fc + 1] % _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _al then
local _bl = _er[_fc + 1] ^ _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _am then
local _bl = _er[_fc + 1] .. _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _an then
local _bl = _er[_fc + 1] == _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _ao then
local _bl = _er[_fc + 1] ~= _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _ap then
local _bl = _er[_fc + 1] < _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _aq then
local _bl = _er[_fc + 1] <= _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _ar then
local _bl = _er[_fc + 1] > _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _as then
local _bl = _er[_fc + 1] >= _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _at then
local _fh = _er[_fc + 1]
local _bl = _fh and _er[_fd + 1] or _fh
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _au then
local _fh = _er[_fc + 1]
local _bl = _fh or _er[_fd + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _av then
local _bl = not _er[_fc + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _aw then
local _bl = -_er[_fc + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _ax then
local _bl = #_er[_fc + 1]
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ey = _ex
_ez = _ez + 1
elseif _ec == _bd then
local _bl = _er[_fe]
if _er[_fc + 1] then
_bl = _er[_fd + 1]
end
_er[_fe] = _bl
_ek(_ef, _fe, _bl)
_ez = _ez + 1
elseif _ec == _ac then
_ez = _fd + 1
elseif _ec == _ad then
if not _er[_fe] then
_ez = _fd + 1
else
_ez = _ez + 1
end
elseif _ec == _ae then
if _er[_fe] then
_ez = _fd + 1
else
_ez = _ez + 1
end
elseif _ec == _y or _ec == _z then
local _fi = _eb[_ez]
local _fj = _er[_fc + 1]
local _fk
if _fd == 255 then
_fk = (_ey > _fc + 1) and _ey or (_fc + 1)
else
_fk = _fc + 1 + _fd
end
local _fl = {}
local _fm = _fk - (_fc + 1)
for _bo = 1, _fm do
_fl[_bo] = _er[_fc + 1 + _bo]
end
local _fn = _e(_fj(_f(_fl, 1, _fm)))
local _eh = _ef.open
for _bo = 1, #_eh do
local _ei = _eh[_bo]
_er[_ei[1]] = _ei[2].v
end
local _fo = _fi
if _ec == _z or _fd == 255 or _fi == 255 then
_fo = _fn.n
end
for _bo = 1, _fo do
_er[_fc + _bo] = _fn[_bo]
end
for _bo = _fo + 1, _fn.n do
_er[_fc + _bo] = nil
end
_ey = _fc + _fo
_ez = _ez + 1
elseif _ec == _aa then
local _fp = _fc
if _fp == 255 then
_fp = _ey - _fb
end
_el(_ef, 1)
_fa = {}
for _bo = 1, _fp do
_fa[_bo] = _er[_fb + _bo]
end
break
elseif _ec == _ab then
_el(_ef, 1)
_fa = { _er[_fe] }
break
elseif _ec == _ay then
local _fq = _do[_ev[_fc + 1] + 1]
local _fr = {}
local _fs = _fq.upvals
for _bo = 1, #_fs do
local _ft = _fs[_bo]
if _ft.in_stack then
_fr[_bo] = _ee(_ef, _ft.index + 1)
else
_fr[_bo] = _ep[_ft.index + 1]
end
end
local _fu = function(...)
return _eo(_fq, _fr, ...)
end
_er[_fe] = _fu
_ek(_ef, _fe, _fu)
_ey = _ex
_ez = _ez + 1
elseif _ec == _bf then
local _fq = _do[_eb[_ez] + 1]
local _fr = {}
local _fs = _fq.upvals
for _bo = 1, #_fs do
local _ft = _fs[_bo]
if _ft.in_stack then
_fr[_bo] = _ee(_ef, _ft.index + 1)
else
_fr[_bo] = _ep[_ft.index + 1]
end
end
local _fu = function(...)
return _eo(_fq, _fr, ...)
end
_er[_fe] = _fu
_ek(_ef, _fe, _fu)
_ey = _ex
_ez = _ez + 1
elseif _ec == _az then
_el(_ef, _fe)
_ez = _ez + 1
elseif _ec == _ba then
local _fv = _eb[_ez]
local _fw = _er[_fe]
local _fp = _fd
if _fp == 255 then
_fp = _ey - _fc
end
for _bo = 1, _fp do
_fw[_fv + _bo] = _er[_fc + _bo]
end
_ez = _ez + 1
elseif _ec == _bb then
local _fp = _fc
if _fp == 255 then
_fp = #_eq - _fd
end
local _fx = _fe
for _bo = 1, _fp do
_er[_fx + _bo - 1] = _eq[_fd + _bo]
end
if _fc == 255 then
_ey = _fx + _fp - 1
end
_ez = _ez + 1
elseif _ec == _bc then
_ez = _ez + 1
else
_cb("unsupported opcode " .. _i(_ec - 1))
end
end
_ed = _ed - 1
return _f(_fa, 1, #_fa)
end
local _fy = 3197815408
local _fz = ((_fy % 65536) * 7919 + (_d(_fy / 65536) % 65536) * 31 + 12345) % 4294967296
if _fz ~= 411919215 then
_k("qc: runtime changed")
end
_do = _de(_a)
if #_do < 1 then
_k("qc: empty image")
end
return _eo(_do[1], {})
