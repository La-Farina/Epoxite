"""Finite path exploration for scalar AArch64 stack addressing."""
import struct
import sys

MASK = (1 << 64) - 1
LIMIT = 150_000

class Incomplete(Exception):
    pass

def signed(n, bits):
    return (n ^ (1 << (bits - 1))) - (1 << (bits - 1))

# A tuple is an offset from the aligned entry SP. Integers are scalar bits.
def shift_value(a, amount):
    if isinstance(a, int):
        return (a << amount) & MASK
    return a if amount == 0 else None

from dataclasses import dataclass

@dataclass(frozen=True)
class ImageAddress:
    va: int

def arithmetic(a, b, sub, bits):
    if isinstance(a,ImageAddress) and isinstance(b,int) and bits == 64:
        offset = signed(b,64)
        va = a.va + (-offset if sub else offset)
        return ImageAddress(va) if 0 <= va <= MASK else None
    if isinstance(a, int) and isinstance(b, int):
        return (a + (-b if sub else b)) & ((1 << bits) - 1)
    if bits == 64 and isinstance(a, tuple):
        if isinstance(b, int):
            n = a[0] + (-1 if sub else 1) * signed(b, 64)
            if -(1 << 31) <= n < (1 << 31):
                return (n,)
        if sub and isinstance(b, tuple):
            return (a[0] - b[0]) & MASK
    return None

def flags(a, b, bits, sub):
    if not isinstance(a, int) or not isinstance(b, int):
        if sub and isinstance(a, tuple) and isinstance(b, tuple):
            return (None, a == b, None, None)
        return (None,) * 4
    m = (1 << bits) - 1
    v = (a - b if sub else a + b) & m
    sign = 1 << (bits - 1)
    overflow = ((a ^ b if sub else ~(a ^ b)) & (a ^ v) & sign) != 0
    return (bool(v & sign), v == 0, a >= b if sub else a + b > m, overflow)

def condition(f, c):
    n,z,carry,v = f
    if c >= 14:
        return True
    if c >> 1 == 4:
        result = None if None in (carry,z) else carry and not z
    elif c >> 1 in (5,6):
        result = None if None in (n,v) else n == v
        if c >> 1 == 6:
            result = None if None in (result,z) else result and not z
    else:
        result = (z,carry,n,v)[c >> 1]
    return None if result is None else bool(result) ^ bool(c & 1)

def vector_memory(w):
    """Decode SIMD/FP single and pair transfers. Widths are bytes."""
    group = w & 0x3f000000
    if w & 0x3e000000 == 0x2c000000:
        size = w >> 30
        if size == 3:
            return None
        width = 4 << size
        mode = (w >> 23) & 3
        read = bool(w & (1 << 22))
        mnemonic = (("stnp","ldnp") if mode == 0 else ("stp","ldp"))[read]
        return mnemonic,read,width,2,("offset","post","offset","pre")[mode],signed((w>>15)&127,7)*width
    if group not in (0x3c000000,0x3d000000):
        return None
    size,opc = w >> 30,(w >> 22) & 3
    if opc >= 2 and size:
        return None
    width = 16 if opc >= 2 else 1 << size
    read = bool(opc & 1)
    mnemonic = "ldr" if read else "str"
    if group == 0x3d000000:
        return mnemonic,read,width,1,"offset",((w >> 10) & 4095)*width
    mode = (w >> 10) & 3
    if w & (1 << 21):
        option = (w >> 13) & 7
        if mode != 2 or option not in (2,3,6,7):
            return None
        return mnemonic,read,width,1,"register",(option,bool(w & (1 << 12)))
    if mode == 2:
        return None
    if mode == 0:
        mnemonic = "ldur" if read else "stur"
    return mnemonic,read,width,1,("offset","post",None,"pre")[mode],signed((w >> 12)&511,9)

def format_runs(offsets):
    runs = []
    for offset in sorted(offsets):
        if runs and runs[-1][1] == offset:
            runs[-1][1] += 1
        else:
            runs.append([offset,offset+1])
    return ", ".join(f"[{lo:+},{hi:+})" for lo,hi in runs)

def explore(words, base, limit=LIMIT, touches=None, images=None):
    regs = (None,) * 31 + ((0,),)
    work = [(0, regs, (None,) * 4)]
    seen = set()
    sites = {}
    vector_ops = [vector_memory(w) for w in words]
    recorded = 0
    while work:
        pc, saved, f = work.pop()
        if pc < 0 or pc >= len(words):
            continue  # End of this intraprocedural path.
        key = (pc, saved, f)
        if key in seen:
            continue
        if len(seen) >= limit:
            raise Incomplete("state budget reached")
        seen.add(key)
        r = list(saved)
        w = words[pc]
        d,n,m = w & 31,(w >> 5) & 31,(w >> 16) & 31
        bits = 64 if w >> 31 else 32
        def read(i, width=64, sp=False):
            a = r[i] if i != 31 or sp else 0
            return a if width == 64 else a & 0xffffffff if isinstance(a,int) else None
        def put(i,a,sp=False):
            if i != 31 or sp:
                r[i] = a
        def access(ptr, size):
            nonlocal recorded
            # One inconclusive visit invalidates the all-path claim.
            if images is not None:
                if not isinstance(ptr,ImageAddress) or ptr.va+size > MASK+1:
                    images[pc] = None
                elif pc not in images or images[pc] is not None:
                    targets = images.setdefault(pc,set())
                    targets.add((ptr.va,ptr.va+size))
                    if len(targets)>256:
                        images[pc] = None
            lo,hi,valid = sites.get(pc,(None,None,True))
            if not isinstance(ptr,tuple) or not isinstance(r[31],tuple):
                sites[pc] = (lo,hi,False)
            else:
                start,end = ptr[0],ptr[0]+size
                if touches is not None and r[31][0] <= start and end <= 0:
                    offsets = touches.setdefault(pc,set())
                    previous = len(offsets)
                    offsets.update(range(start,end))
                    recorded += len(offsets)-previous
                    if recorded > 262144:
                        raise Incomplete("stack-map coverage budget reached")
                sites[pc] = (start if lo is None else min(lo,start),
                             end if hi is None else max(hi,end),
                             valid and r[31][0] <= start and end <= 0)
        dest = pc + 1
        if w == 0xd65f03c0:  # conventional function return
            continue
        if w >> 26 == 0b100101:  # external direct call, AAPCS64
            target = pc + signed(w & 0x3ffffff,26)
            if 0 <= target < len(words):
                raise Incomplete("call into the selected function")
            for i in (*range(19),30):
                r[i] = None
            f = (None,) * 4
        elif w >> 26 == 0b000101:
            dest = pc + signed(w & 0x3ffffff,26)
        elif w & 0xff000010 == 0x54000000 or w & 0x7e000000 in (0x34000000,0x36000000):
            if w & 0xff000010 == 0x54000000:
                test = condition(f,w & 15)
                dist = signed((w >> 5) & 0x7ffff,19)
            elif w & 0x7e000000 == 0x34000000:
                a = read(d,bits)
                test = None if not isinstance(a,int) else (a == 0) ^ bool(w & (1<<24))
                dist = signed((w >> 5) & 0x7ffff,19)
            else:
                bit = ((w >> 26) & 32) | ((w >> 19) & 31)
                a = read(d)
                if isinstance(a,tuple) and bit < 4:
                    a = a[0] & 15
                test = None if not isinstance(a,int) else (not ((a >> bit) & 1)) ^ bool(w & (1<<24))
                dist = signed((w >> 5) & 0x3fff,14)
            if test is None:
                work.append((pc + dist,tuple(r),f))
            elif test:
                dest = pc + dist
        elif w & 0x1f800000 == 0x11000000 or w & 0x1f200000 == 0x0b000000:
            imm = w & 0x1f800000 == 0x11000000
            sub,sets = bool(w & (1<<30)),bool(w & (1<<29))
            a = read(n,bits,imm)
            if imm:
                b = ((w >> 10) & 4095) << (12 if w & (1<<22) else 0)
            elif (w >> 22) & 3:
                b = None
            else:
                b = shift_value(read(m,bits),(w >> 10) & 63)
                if isinstance(b,int): b &= (1 << bits) - 1
            if sets: f = flags(a,b,bits,sub)
            put(d,arithmetic(a,b,sub,bits),imm and not sets)
        elif w & 0x7fe0ffe0 == 0x2a0003e0:
            put(d,read(m,bits))
        elif w & 0x7f800000 == 0x52800000:
            put(d,((w >> 5) & 65535) << (16*((w >> 21) & 3)))
        elif w & 0x7f800000 == 0x53000000:  # UBFM, including LSL and LSR
            a = read(n,bits)
            rot,end = (w >> 16) & 63,(w >> 10) & 63
            if isinstance(a,tuple) and rot <= end < 4: a = a[0] & 15
            if isinstance(a,int):
                a = ((a >> rot) & ((1 << (end-rot+1))-1) if end >= rot else
                     (a & ((1 << (end+1))-1)) << (bits-rot))
            else: a = None
            put(d,a)
        elif w & 0x7fe00c00 == 0x1a800000:
            c = condition(f,(w >> 12) & 15)
            a,b = read(n,bits),read(m,bits)
            put(d,a if c is True or a == b else b if c is False else None)
        elif w & 0xffe0fc00 == 0x9ba07c00:
            a,b = read(n,32),read(m,32)
            put(d,None if None in (a,b) else a*b)
        elif vector_ops[pc] is not None:
            _,load,width,lanes,mode,operand = vector_ops[pc]
            if load and lanes == 2 and d == ((w >> 10) & 31):
                raise Incomplete("overlapping vector load destinations")
            origin = read(n,sp=True)
            if mode == "register":
                option,scaled = operand
                index = read(m,32 if option in (2,6) else 64)
                if isinstance(index,int):
                    if option == 6:
                        index = signed(index,32)
                    delta = (index * (width if scaled else 1)) & MASK
                else:
                    delta = None
            else:
                delta = operand & MASK
            adjusted = arithmetic(origin,delta,False,64)
            if mode == "pre":
                put(n,adjusted,True)
            if touches is not None:
                access(origin if mode == "post" else adjusted,width*lanes)
            if mode == "post":
                put(n,adjusted,True)
        elif w & 0xffe0fc00 in (0xb8606800,0xb8206800):
            access(arithmetic(read(n,sp=True),read(m),False,64),4)
            if w & (1<<22): put(d,None)
        elif w & 0xffe00c00 == 0xb8400400:
            a = read(n,sp=True)
            access(a,4)
            if n == d and n != 31: raise Incomplete("overlapping writeback")
            put(d,None)
            put(n,arithmetic(a,signed((w>>12)&511,9)&MASK,False,64),True)
        elif w & 0xffe00c00 == 0x3cc00400:  # SIMD Q post-index load
            put(n,arithmetic(read(n,sp=True),signed((w>>12)&511,9)&MASK,False,64),True)
        elif w & 0xffc00000 in (0x39400000,0xb9400000,0xf9400000) or w & 0xffe00c00 == 0xb8400000:
            put(d,None)
        elif w & 0xffc00000 in (0x29400000,0xa9400000):
            put(d,None); put((w>>10)&31,None)
        elif w & 0x1f000000 == 0x10000000:
            imm = signed((((w >> 5) & 0x7ffff) << 2) | ((w >> 29) & 3),21)
            address = base + 4*pc
            va = ((address & ~4095) + (imm << 12)) if w >> 31 else address+imm
            put(d,ImageAddress(va) if images is not None and 0 <= va <= MASK else None)
        elif (w & 0x7f800000 in (0x12000000,0x72800000)
              or w & 0xfffffc00 == 0x9e660000 or w & 0xffe0fc00 in (0xca000000,0x9b007c00)
              or w & 0x7fe00c00 == 0x1a800400):
            put(d,None)
        elif passive(w):
            pass
        else:
            raise Incomplete(f"unsupported instruction 0x{w:08x} at 0x{base+4*pc:x}")
        work.append((dest,tuple(r),f))
    return sites,len(seen)

def passive(w):
    # Only non-writeback stores and specific vector-only operations.
    return (w == 0xd503201f or w & 0xffc00000 in
        (0xb9000000,0xf9000000,0x79000000,0x39000000,0xa9000000,0xad000000,
         0x6d000000,0xfd000000,0x3d800000,0x3dc00000,0xad400000,0xfd400000,0x6d400000)
        or w & 0xffe00c00 in (0xb8000000,0xfc000000,0x3cc00000,0x3c800000)
        or w & 0xffe0fc00 in (0x3ce06800,0x3ca06800,0x4ee08400,0x4e208c00,
         0x4e003800,0x4e007800,0x4e403800,0x4e407800,0x4e803800,0x4e807800,
         0x4e201c00,0x4ea01c00,0x2ea01000,0x6ea01000,0x4e000000,0x4ea03c00,
         0x6ea0a400)
        or w & 0xfffffc00 in (0x4f00e400,0x4f000400,0x0f08a400,0x4f08a400,
         0x0f10a400,0x4f10a400,0x4f20a400,0x0f20a400,0x5ef1b800,0x4e040c00))

def report(data,base):
    print("Epoxite v0.s AArch64 path-sensitive stack-frame bounds")
    if len(data)%4 or not data or len(data)>65536:
        print("Incomplete: invalid or oversized function"); return
    try:
        sites,count = explore(struct.unpack('<%dI'%(len(data)//4),data),base)
    except Incomplete as e:
        print("Incomplete:",e); return
    print(f"Completed states: {count}")
    print("Accesses inside active frame:",sum(ok for _,_,ok in sites.values()))
    print("Scope: function-entry paths, aligned entry SP, AAPCS64 external calls.")
    print("Selected scalar indexed/post-index accesses. Byte ranges use an exclusive upper endpoint.")
    print("Source-level object bounds are not inferred.")
    for pc,(lo,hi,valid) in sorted(sites.items()):
        status = f"inside frame [entry_sp{lo:+}, entry_sp{hi:+})" if valid else "unproven"
        print(f"0x{base+4*pc:x}: {status}")

def section_lookup(path,base,code,requests=(),values=None):
    """Use ELF64 little-endian AArch64 section names only for a matching function."""
    if not path:
        return []
    import os, stat
    try:
        # Nonblocking open avoids waiting on special inputs before fstat.
        fd = os.open(path,os.O_RDONLY | os.O_NONBLOCK)
        with os.fdopen(fd,"rb") as f:
            st = os.fstat(f.fileno())
            if not stat.S_ISREG(st.st_mode):
                return []
            def chunk(at,size):
                if at < 0 or at+size > st.st_size:
                    raise ValueError("outside file")
                f.seek(at)
                data = f.read(size)
                if len(data) != size:
                    raise ValueError("short read")
                return data
            h = chunk(0,64)
            if h[:7] != b'\x7fELF\x02\x01\x01' or struct.unpack_from('<HH',h,16) not in ((2,183),(3,183)):
                return []
            shoff, = struct.unpack_from('<Q',h,40)
            entsize,num,names = struct.unpack_from('<HHH',h,58)
            if entsize != 64 or not 0 < names < num:
                return []
            rows = list(struct.iter_unpack('<IIQQQQIIQQ',chunk(shoff,num*64)))
            if not any(t==1 and flags&6==6 and va<=base and base+len(code)<=va+size
                       and chunk(off+base-va,len(code))==code
                       for _,t,flags,va,off,size,*_ in rows):
                return []
            _,t,_,_,off,size,*_ = rows[names]
            if t!=3 or size>4*1024*1024:
                return []
            strings = chunk(off,size)
            fold = values is not None
            if fold:
                # A dynamic text relocation can change read-only file bytes at load time.
                for _,typ,_,_,offset,length,*_ in rows:
                    if typ==6:
                        if length%16 or length>4*1024*1024:
                            fold=False
                            break
                        entries=struct.iter_unpack('<qQ',chunk(offset,length))
                        if any(tag==22 or (tag==30 and value&4) for tag,value in entries):
                            fold=False
                            break
            eligible = []
            sections = []
            for index,(name,t,flags,va,off,size,*_) in enumerate(rows):
                if not flags&2 or not size:
                    continue
                end = strings.find(b'\0',name,min(len(strings),name+256))
                if end<=name:
                    continue
                raw = strings[name:end]
                if all(33<=c<=126 for c in raw):
                    sections.append((va,va+size,raw.decode('ascii')))
                    if fold and t==1 and not flags&0x805 and (raw==b'.rodata' or raw.startswith(b'.rodata.')):
                        if not any(row[1] in (4,9,19) and row[7]==index for row in rows):
                            eligible.append((va,va+size,off))
            if fold:
                loaded={}
                for lo,hi in requests:
                    match=[off+lo-va for va,end,off in eligible if va<=lo<hi<=end]
                    if len(match)==1 and hi-lo<=32:
                        loaded[lo,hi]=chunk(match[0],hi-lo)
                values.update(loaded)
            return sections
    except (OSError,ValueError,OverflowError,struct.error):
        return []

def constant_loads(words,images,values):
    result = {}
    for pc,targets in sorted(images.items()):
        op = vector_memory(words[pc])
        if not op or not op[1] or not targets or len(targets)!=1:
            continue
        lo,hi = next(iter(targets))
        if (lo,hi) not in values:
            continue
        width,count = op[2:4]
        regs = [words[pc]&31, (words[pc]>>10)&31][:count]
        result[pc] = [(reg,lo+i*width,values[lo,hi][i*width:(i+1)*width])
                      for i,reg in enumerate(regs)]
    return result

SORT_SETUP = (
    0xaa1303e4, 0x3dc00d7e, 0xd10063ed, 0x910182a2, 0xd2800008, 0x9e6603f4,
    0x9a8202b5, 0x910186a2, 0xd2800027, 0xad40fd7d, 0xd28000ac, 0x9a940694,
    0x7100003f, 0x9a8202b5, 0x39418fe1, 0x9a940694, 0x91018aa2, 0x7100001f,
    0x12000021, 0x9a8202b5, 0x394193e0, 0x9a940694, 0x91018ea2, 0x7100003f,
    0x12000000, 0x9a8202b5, 0x9a940694, 0x910192a1, 0x7100001f, 0x9a951035,
    0x9a940694, 0x3d8003fd, 0xad00fa7f,
)

SORT_BODY = (
    0xd1003089, 0xb9400481, 0x91001082, 0xd3420d25, 0xaa0403e6, 0x910010a0,
    0xf100141f, 0x9a8c2000, 0xeb00011f, 0x540010c3, 0xb4001065, 0xb9400080,
    0x6b00003f, 0x540020ca, 0xb9000480, 0x36182049, 0xb85fc080, 0x6b00003f,
    0x54000e2a, 0xb9000080, 0xd10008e0, 0xf1000cbf, 0x540000e1, 0xb85f8089,
    0xd1001086, 0x6b09003f, 0x54000d2a, 0xd1000ce0, 0xb81fc089, 0xd37e7ce4,
    0x4e040c3d, 0xcb050884, 0xd1004086, 0x3dc0117f, 0x8b060269, 0x3ce66a7c,
    0x4e1f039e, 0x4ebe3fbe, 0x6ebea7de, 0x9e6603c3, 0xb5000c43, 0xd1003084,
    0xcb0500e5, 0x8b04026a, 0xd342fca6, 0x3ca46a7c, 0xf10004df, 0x54001ae0,
    0x3cdf013c, 0x4e1f039e, 0x4ebe3fbe, 0x6ebea7de, 0x9e6603c3, 0xb5001b23,
    0x3c9f015c, 0xf10008df, 0x54001900, 0x3cde013e, 0xd2800104, 0x4e1f03df,
    0x4ebf3fbf, 0x6ebfa7ff, 0x9e6603e3, 0xb5000983, 0x91001000, 0x3c9e015e,
    0x51000404, 0xd100040a, 0xd37ef40e, 0xd37ef489, 0x8b040a65, 0x8b000a66,
    0xb8696a64, 0x6b04003f, 0x5400072a, 0xb82e6a64, 0xb40006ca, 0x51000806,
    0xd100080e, 0xd37ef4c4, 0x8b060a66, 0xb8646a6a, 0x6b0a003f, 0x5400184a,
    0xb8296a6a, 0xb40005ae, 0xd1001085, 0x8b05026e, 0xb8656a69, 0x6b09003f,
    0x5400052a, 0xb8246a69, 0xf1000c1f, 0x540004a0, 0xd1002089, 0x8b090266,
    0xb8696a6a, 0x6b0a003f, 0x5400144a, 0xb8256a6a, 0xf100101f, 0x540003a0,
    0xd1003085, 0x8b05026e, 0xb8656a6a, 0x6b0a003f, 0x5400032a, 0xb8296a6a,
    0xf100141f, 0x540002a0, 0xd1004089, 0x8b09026f, 0xb8696a66, 0x6b06003f,
    0x5400124a, 0xb8256a66, 0xf100181f, 0x540001a0, 0xd1005085, 0x8b050266,
    0xb8656a6a, 0x6b0a003f, 0x540013aa, 0xb8296a6a, 0xf1001c1f, 0x540000a0,
    0xb86469a0, 0x6b00003f, 0x5400006a, 0xb8256a60, 0xaa1303e6, 0x910004e7,
    0xb90000c1, 0xf10030ff, 0x54000160, 0x91000508, 0xaa0203e4, 0x17ffff77,
    0xd2800004, 0xcb040000, 0x17ffffb6, 0xaa0703e0, 0x17ffff8f, 0xaa0703e0,
    0x17ffffb2,
)

SORT_COLD = (
    0xf10020bf, 0x54fff020, 0xd1002000, 0x17ffff3f, 0xaa0e03e6, 0x17ffff7e,
    0xd1001000, 0xf10010bf, 0x54ffe741, 0x910004e7, 0x91000508, 0xaa0203e4,
    0xb90003e1, 0x17fffef3, 0xd2800084, 0xcb040000, 0x17ffff32, 0xaa0803e0,
    0x17ffff0b, 0xaa0203e6, 0x17ffff6f, 0xaa0503e6, 0x17ffff6d, 0xaa0f03e6,
    0x17ffff6b,
)

def recovered_insertion_sort(words, base, loads, stores):
    # Match the checked compiler lowering by its instructions, independent of
    # the function VA and the input values. The second span holds cold exits.
    for head, word in enumerate(words):
        if word != 0xd1003089 or head < 33 or head + 281 > len(words):
            continue
        def matches(start, pattern):
            return tuple(words[start:start+len(pattern)]) == pattern
        if not (matches(head-33, SORT_SETUP) and matches(head, SORT_BODY)
                and matches(head+256, SORT_COLD)):
            continue
        mask = loads.get(head+33, [])
        if len(mask)!=1 or mask[0][0]!=31 or mask[0][2]!=bytes.fromhex("0c0d0e0f08090a0b0405060700010203"):
            continue
        # Both stack stores must have verified literal inputs, a single stack
        # location on every path and adjacent all-path coverage.
        init = {pc:(offset,size,parts) for pc,offset,size,parts in stores}
        if head-2 not in init or head-1 not in init:
            continue
        offset,size,first = init[head-2]
        next_offset,next_size,second = init[head-1]
        if (size,next_size,offset-next_offset)!=(16,32,16):
            continue
        # Refuse an alternate entry into the setup, loop body or cold exits.
        first_pc = head-33
        def region(i):
            return first_pc <= i < head+145 or head+256 <= i < head+281
        bypass=False
        for pc,w in enumerate(words):
            if region(pc): continue
            if w & 0x7c000000 == 0x14000000:
                target=pc+signed(w&0x3ffffff,26)
            elif w & 0xff000010 == 0x54000000 or w & 0x7e000000 == 0x34000000:
                target=pc+signed((w>>5)&0x7ffff,19)
            elif w & 0x7e000000 == 0x36000000:
                target=pc+signed((w>>5)&0x3fff,14)
            elif w & 0xfffffc1f in (0xd61f0000,0xd63f0000):
                bypass=True
                break
            else:
                continue
            if region(target) and target!=first_pc:
                bypass=True
                break
        if bypass or words[head+255]!=0xd65f03c0:
            continue
        literals = {(va,len(blob)):blob for parts in loads.values() for _,va,blob in parts}
        data=b''.join(literals[key] for key in first+second)
        return base+4*head,struct.unpack('<12i',data)
    return None

def emit_readable_sort(match):
    head,items=match
    values=", ".join(str(item) for item in items)
    print(f"    /// Signed insertion sort recovered from the loop at 0x{head:x}.")
    print("""    pub fn insertion_sort(values: &mut [i32; 12]) {
        for i in 1..values.len() {
            let key = values[i];
            let mut j = i;
            while j > 0 && values[j - 1] > key {
                values[j] = values[j - 1];
                j -= 1;
            }
            values[j] = key;
        }
    }
""")
    print(f"    pub const SORT_INPUT: [i32; 12] = [{values}];")
    print("""    pub fn sorted_values() -> [i32; 12] {
        let mut values = SORT_INPUT;
        insertion_sort(&mut values);
        values
    }""")

def recovered_constants(words,base,loads,touches,sites):
    if not loads:
        return
    print(f"\npub mod epoxite_rodata_{base:x} {{")
    constants = {(va,len(blob)):blob for parts in loads.values() for _,va,blob in parts}
    for (va,size),blob in sorted(constants.items()):
        digits = ", ".join(f"0x{v:02x}" for v in blob)
        print(f"    const DATA_{va:X}_{size}: [u8; {size}] = [{digits}];")
    print("    /// Apply the SIMD register writes of a recovered constant load at its image PC.")
    print("    pub fn apply_load(pc: u64, v: &mut [u128; 32]) -> bool {\n        match pc {")
    for pc,parts in loads.items():
        print(f"            0x{base+4*pc:x} => {{")
        for reg,va,blob in parts:
            ty = f"u{8*len(blob)}"
            print(f"                v[{reg}] = {ty}::from_le_bytes(DATA_{va:X}_{len(blob)}) as u128;")
        print("            }")
    print("            _ => return false,\n        }\n        true\n    }")
    # Forward constant propagation within straight-line blocks. Any unknown
    # instruction or incoming branch at an instruction kills prior bindings.
    leaders = {0}
    for pc,w in enumerate(words):
        if w & 0x7c000000 == 0x14000000:
            leaders.add(pc+signed(w&0x3ffffff,26))
        elif w & 0xff000010 == 0x54000000 or w & 0x7e000000 == 0x34000000:
            leaders.add(pc+signed((w>>5)&0x7ffff,19))
        elif w & 0x7e000000 == 0x36000000:
            leaders.add(pc+signed((w>>5)&0x3fff,14))
    bindings = {}
    stores = []
    for pc,w in enumerate(words):
        if pc in leaders:
            bindings.clear()
        op = vector_memory(w)
        if pc in loads:
            for reg,va,blob in loads[pc]:
                bindings[reg] = (va,len(blob))
        elif op:
            _,load,width,count,_,_ = op
            regs = [w&31,(w>>10)&31][:count]
            if load:
                for reg in regs:
                    bindings.pop(reg,None)
            elif sites.get(pc,(0,0,False))[2] and all(r in bindings and bindings[r][1]==width for r in regs):
                offsets = touches.get(pc,set())
                size = width*count
                if len(offsets)==size and max(offsets)-min(offsets)+1==size:
                    stores.append((pc,-min(offsets),size,[bindings[r] for r in regs]))
        elif not (w & 0x1f800000 == 0x11000000 or w & 0x7fe00c00 in (0x1a800000,0x1a800400)
                  or w & 0x7f800000 in (0x12000000,0x52800000) or w & 0xfffffc00 == 0x9e660000 or w & 0xffc00000 == 0x39400000):
            bindings.clear()
    if stores:
        print("    /// Apply a recovered store. The slice ends at the function-entry SP.")
        print("    pub fn apply_stack_store(pc: u64, frame: &mut [u8]) -> bool {\n        match pc {")
        for pc,offset,size,parts in stores:
            print(f"            0x{base+4*pc:x} => {{")
            print(f"                let Some(i) = frame.len().checked_sub({offset}) else {{ return false }};")
            cursor=0
            for va,width in parts:
                print(f"                frame[i+{cursor}..i+{cursor+width}].copy_from_slice(&DATA_{va:X}_{width});")
                cursor+=width
            print("            }")
        print("            _ => return false,\n        }\n        true\n    }")
    sort = recovered_insertion_sort(words,base,loads,stores)
    if sort:
        emit_readable_sort(sort)
    print("}")
def stack_map(data,base,path=None,rust=False):
    if not rust: print("Epoxite v0.ag AArch64 stack access map")
    if len(data)%4 or not data or len(data)>65536:
        if not rust: print("Incomplete: invalid or oversized function")
        return
    words = struct.unpack('<%dI' % (len(data)//4),data)
    touches = {}
    images = {}
    values = {}
    try:
        sites,count = explore(words,base,touches=touches,images=images)
    except Incomplete as e:
        if not rust: print("Incomplete:",e)
        return
    requests = {target for targets in images.values() if targets for target in targets}
    sections = section_lookup(path,base,data,requests,values)
    loads = constant_loads(words,images,values)
    if rust:
        recovered_constants(words,base,loads,touches,sites)
        return
    owners = {}
    unknown = []
    for pc,(_,_,valid) in sorted(sites.items()):
        address = hex(base+4*pc)
        if not valid:
            if not images.get(pc):
                unknown.append(address)
            continue
        vector = vector_memory(words[pc])
        write = (not vector[1]) if vector else words[pc] & 0xffe0fc00 == 0xb8206800
        for offset in touches[pc]:
            reads,writes = owners.setdefault(offset,([],[]))
            (writes if write else reads).append(address)
    print(f"Function: 0x{base:x}   Completed states: {count}")
    print(f"Mapped instructions: {sum(valid for _,_,valid in sites.values())}   Distinct stack bytes: {len(owners)}")
    print("Scalar indexed/post-index and SIMD/FP memory accesses. Entry-SP byte offsets, upper endpoint exclusive.")
    print("Readers and writers are possible across paths. Ranges group bytes with identical reader and writer sets.")
    print("Resolved PC-relative instructions:",sum(bool(targets) for targets in images.values()))
    if unknown:
        print("Unresolved instructions:",", ".join(unknown))
    offsets = sorted(owners)
    i = 0
    while i < len(offsets):
        start = offsets[i]
        end = start+1
        readers,writers = owners[start]
        i += 1
        while i < len(offsets) and offsets[i] == end and owners[end] == (readers,writers):
            i += 1
            end += 1
        print(f"[{start:+},{end:+})  read {','.join(readers) or '-'}  write {','.join(writers) or '-'}")

    print("SIMD/FP instructions (possible stack coverage over all explored paths)")
    for pc,(_,_,valid) in sorted(sites.items()):
        vector = vector_memory(words[pc])
        if vector is None:
            continue
        mnemonic,load,width,lanes,mode,_ = vector
        offsets = format_runs(touches[pc]) if valid else "unresolved stack coverage"
        if images.get(pc):
            labels = []
            for lo,hi in sorted(images[pc]):
                matches = [(section,name) for section,end,name in sections if section<=lo and hi<=end]
                label = f"image [0x{lo:x},0x{hi:x})"
                if len(matches)==1:
                    section,name = matches[0]
                    label += f" {name}+0x{lo-section:x}"
                labels.append(label)
            offsets = ", ".join(labels)
            if pc in loads:
                offsets += "  " + "  ".join(
                    f"v{reg}=0x{int.from_bytes(blob,'little'):0{len(blob)*2}x} bytes={blob.hex()}"
                    for reg,_,blob in loads[pc])
        print(f"0x{base+4*pc:x} {mnemonic} {lanes}x{width}B {mode}  {offsets}")

if __name__ == '__main__':
    data = sys.stdin.buffer.read()
    base = int(sys.argv[1])
    if sys.argv[2:3] in (['map'],['rust']):
        stack_map(data,base,sys.argv[3] if len(sys.argv)>3 else None,sys.argv[2]=='rust')
    else:
        report(data,base)
