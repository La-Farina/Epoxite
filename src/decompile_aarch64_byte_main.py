"""Recognize the AArch64 debug byte-summary main and resolve its external references."""
import struct
import sys

SHAPE = (
    0xd10243ff, 0xa9087bfd, 0x910203fd, 0xf00000e0, 0xf947f400, 0xf9400001,
    0xf9003fe1, 0xd2800001, 0x910043e0, 0x4f00041f, 0x3d80001f, 0x3d80041f,
    0x3d80081f, 0x3d800c1f, 0x3d80101f, 0x3d80141f, 0x9e6603e1, 0xf9003001,
    0x528d5100, 0x72a487e0, 0xb90073e0, 0x52802000, 0xb90077e0, 0x14000004,
    0xb9400fe1, 0x910043e0, 0x97ffffa3, 0x97ffff4d, 0xb9000fe0, 0xb9400fe0,
    0x3100041f, 0x54ffff21, 0xf00000e0, 0xf947ec00, 0xf9400000, 0x97ffff4d,
    0x7100001f, 0x54000060, 0x52800020, 0x14000023, 0xf9400be0, 0xf9400fe1,
    0xf94013e2, 0xb94073e3, 0x2a0303e4, 0xaa0203e3, 0xaa0103e2, 0xaa0003e1,
    0x90000000, 0x912fc000, 0x97ffff3a, 0xb9000bff, 0x1400000d, 0xb9400be0,
    0x91001000, 0xd37df000, 0x910043e1, 0xf8606820, 0xaa0003e1, 0x90000000,
    0x91302000, 0x97ffff2f, 0xb9400be0, 0x11000400, 0xb9000be0, 0xb9400be0,
    0x71001c1f, 0x54fffe49, 0x90000000, 0x91304000, 0x97ffff1e, 0x3100041f,
    0x1a9f17e0, 0x12001c00, 0x2a0003e1, 0xf00000e0, 0xf947f400, 0xf9403fe3,
    0xf9400002, 0xeb020063, 0xd2800002, 0x54000040, 0x97ffff06, 0x2a0103e0,
    0xa9487bfd, 0x910243ff, 0xd65f03c0,
)

OPT = (
    0x4f00041f, 0xd10343ff, 0xf00000e0, 0xf947f400, 0xa9077bfd, 0x9101c3fd,
    0xa90853f3, 0x528d5113, 0xd2800014, 0xa9095bf5, 0x72a487f3, 0xd2800015,
    0xa90a63f7, 0x528f3737, 0x52802018, 0xa90b6bf9, 0x72b3c6f7, 0xd2800019,
    0xf90063fb, 0xd280001a, 0xf00000f6, 0xf947eed6, 0xf9400001, 0xf90037e1,
    0xd2800001, 0x910003fb, 0xad007fff, 0xad017fff, 0xad027fff, 0x14000013,
    0x53057c01, 0x91000739, 0x91001021, 0xd37df021, 0xf8616b62, 0x91000442,
    0xf8216b62, 0x6b18001f, 0x54000060, 0x910006b5, 0xd2800039, 0x4a130013,
    0xeb19035f, 0x9a99235a, 0x91000694, 0x2a0003f8, 0x13936e73, 0x0b170273,
    0xf94002c0, 0x97ffffab, 0x3100041f, 0x54fffd61, 0xf94002c0, 0x97ffffbb,
    0x2a0003e1, 0x52800020, 0x34000201, 0xf00000e1, 0xf947f421, 0xf94037e3,
    0xf9400022, 0xeb020063, 0xd2800002, 0x54000421, 0xf94063fb, 0xa9477bfd,
    0xa94853f3, 0xa9495bf5, 0xa94a63f7, 0xa94b6bf9, 0x910343ff, 0xd65f03c0,
    0xaa1403e2, 0x90000014, 0x912e8294, 0x2a1303e5, 0xd2800013, 0xaa1a03e4,
    0xaa1503e3, 0x90000001, 0x912e2021, 0x97ffff87, 0x8b130f60, 0xaa1403e1,
    0x91000673, 0xf9401002, 0x52800020, 0x97ffff81, 0xf100227f, 0x54ffff21,
    0x90000000, 0x912e6000, 0x97ffff90, 0x3100041f, 0x1a9f17e0, 0x17ffffda,
    0x97ffff80,
)

START = (
    0xd503245f, 0xd280001d, 0xd280001e, 0xaa0003e5, 0xf94003e1, 0x910023e2,
    0x910003e6, 0xf00000e0, 0xf947f800, 0xd2800003, 0xd2800004, 0x97ffff55,
    0x97ffff6c,
)

def sign(x,n):
    return (x ^ (1 << (n-1))) - (1 << (n-1))

def recover(data, addr):
    def take(offset,n):
        if offset<0 or n<0 or offset+n>len(data): raise ValueError()
        return data[offset:offset+n]
    if take(0,7)!=b'\x7fELF\x02\x01\x01' or struct.unpack_from('<HH',data,16) not in ((2,183),(3,183)):
        return None
    size,num=struct.unpack_from('<HH',data,58)
    if size!=64 or not num: return None
    shoff,=struct.unpack_from('<Q',data,40)
    secs=list(struct.iter_unpack('<IIQQQQIIQQ',take(shoff,num*size)))
    def mapped(va,n,required=2,forbidden=0):
        hits=[s for s in secs if s[1]==1 and s[2]&required==required and not s[2]&forbidden
              and s[3]<=va and va+n<=s[3]+s[5]]
        if len(hits)!=1: raise ValueError()
        s=hits[0]
        return take(s[4]+va-s[3],n)
    def page(word,pc):
        return (pc&~4095)+(sign(((word>>5&0x7ffff)<<2)|(word>>29&3),21)<<12)
    optimized = addr is None
    if optimized:
        entry,=struct.unpack_from('<Q',data,24)
        start=struct.unpack('<13I',mapped(entry,52,6,1))
        for i,(insn,expected) in enumerate(zip(start,START)):
            mask={7:0x60ffffe0,8:0x003ffc00,11:0x03ffffff,12:0x03ffffff}.get(i,0)
            if (insn^expected)&~mask: return None
        slot=page(start[7],entry+28)+8*(start[8]>>10&4095)
        matches=[]
        for sec in secs:
            if sec[1]==4 and sec[2]&2:
                for dest,kind,addend in struct.iter_unpack('<QQq',take(sec[4],sec[5])):
                    if dest==slot:
                        if kind!=1027 or addend<0: return None
                        matches.append(addend)
        if len(matches)!=1: return None
        addr,=matches
        w=struct.unpack('<97I',mapped(addr,388,6,1))
        refs={2,20,57,73,79,90}
        calls={49,53,81,87,92,96}
        immediates={7,10,13,14,16}
        shape=OPT
    else:
        w=struct.unpack('<87I',mapped(addr,348,6,1))
        refs={3,32,48,59,68,75}
        calls={26,27,35,50,61,70,82}
        immediates={18,19,21}
        shape=SHAPE
    for i,(word,expected) in enumerate(zip(w,shape)):
        mask=(0x60ffffe0 if i in refs else 0x003ffc00 if i-1 in refs
              else 0x03ffffff if i in calls else 0x001fffe0 if i in immediates
              else 31<<10 if optimized and i==46 else 0)
        if (word^expected)&~mask: return None
    def ref(i,scale):
        return page(w[i],addr+4*i)+(w[i+1]>>10&4095)*scale
    def target(i):
        return addr+4*i+4*sign(w[i]&0x3ffffff,26)
    needed={}
    def require(slot,kind,name):
        item=(kind,name)
        if slot in needed and needed[slot]!=item: raise ValueError()
        needed[slot]=item
    if optimized:
        imports=((49,b'getc'),(53,b'ferror'),(81,b'__printf_chk'),(87,b'__printf_chk'),
                 (92,b'puts'),(96,b'__stack_chk_fail'))
        stubs=[(entry+4*i+4*sign(start[i]&0x3ffffff,26),name)
               for i,name in ((11,b'__libc_start_main'),(12,b'abort'))]
        stream,guard,guard_again=20,2,57
        prefix,binfmt,newline=79,73,90
    else:
        imports=((27,b'getchar'),(35,b'ferror'),(50,b'printf'),(61,b'printf'),(70,b'puts'),(82,b'__stack_chk_fail'))
        stubs=[]
        stream,guard,guard_again=32,3,75
        prefix,binfmt,newline=48,59,68
    stubs.extend((target(i),name) for i,name in imports)
    for va,name in stubs:
        a,b,c,d=struct.unpack('<4I',mapped(va,16,6,1))
        if a&0x9f00001f!=0x90000010 or b&0xffc003ff!=0xf9400211 or c&0xffc003ff!=0x91000210 or d!=0xd61f0220:
            return None
        slot=(b>>10&4095)*8
        if slot!=c>>10&4095: return None
        require(page(a,va)+slot,1026,name)
    require(ref(stream,8),1025,b'stdin')
    require(ref(guard,8),1025,b'__stack_chk_guard')
    if ref(guard,8)!=ref(guard_again,8): return None
    rorefs=[(ref(i,1),v) for i,v in ((prefix,b'%lu %lu %lu %08x\0'),(binfmt,b' %lu\0'),(newline,b'\0'))]
    for va,v in rorefs:
        if mapped(va,len(v),2,5)!=v: return None
    found=set()
    for sec in secs:
        if sec[1]!=4 or sec[2]&2==0: continue
        if sec[9]!=24: return None
        sym=secs[sec[6]]
        if sym[1]!=11 or sym[9]!=24: return None
        strings=secs[sym[6]]
        if strings[1]!=3: return None
        for slot,info,addend in struct.iter_unpack('<QQq',take(sec[4],sec[5])):
            if any(va-7<=slot<va+len(v) for va,v in rorefs): return None
            if slot not in needed: continue
            kind,name=needed[slot]
            idx=info>>32
            if info&0xffffffff!=kind or addend or slot in found or idx>=sym[5]//24: return None
            off,_,_,section,_,_=struct.unpack('<IBBHQQ',take(sym[4]+idx*24,24))
            if section or off+len(name)+1>strings[5] or take(strings[4]+off,len(name)+1)!=name+b'\0': return None
            found.add(slot)
    if found!=needed.keys(): return None
    if optimized:
        def immediate(i): return (w[i]>>5)&65535
        return immediate(7)|(immediate(10)<<16),immediate(14),immediate(13)|(immediate(16)<<16),(w[46]>>10)&31
    return target(26), ((w[18]>>5)&65535)|(((w[19]>>5)&65535)<<16), (w[21]>>5)&65535


def recover_cpp(data):
    # This profile uses file offsets from the verified load commands. Verify
    # both load segments, including the program headers, GOT and relocations.
    import hashlib
    if len(data) < 0x10010:
        return None
    image = bytearray(data[:0x1f18])
    # Section-table location/size and the build-id payload are build metadata.
    image[40:48] = bytes(8)
    image[58:64] = bytes(6)
    image[0x280:0x294] = bytes(20)
    def field(offset, shift, width):
        word, = struct.unpack_from('<I', image, offset)
        mask = (1 << width) - 1
        struct.pack_into('<I', image, offset, word & ~(mask << shift))
        return (word >> shift) & mask
    seed = field(0xfb4, 5, 16) | (field(0xfb8, 5, 16) << 16)
    sentinel = field(0xfc0, 5, 16)
    rotation = field(0x1380, 10, 5)
    increment = field(0x1384, 5, 16) | (field(0x1388, 5, 16) << 16)
    signature = hashlib.sha256(image + data[0xfcd0:0x10010]).hexdigest()
    if signature == '167f8e8d4e15806872feccdab34a81f4f21d9a55013f9550851febad94b4e5d2':
        return seed, sentinel, increment, rotation
    return None


def recover_cpp_release(data):
    # The stripped executable inlines Summary::add and Summary::write in main.
    # Require the verified load commands, code, runtime bindings and data layout.
    import hashlib
    if len(data) < 0x10010:
        return None
    image = bytearray(data[:0x103c])
    seed, sentinel = struct.unpack_from('<II', image, 0xf08)
    image[0xf08:0xf10] = bytes(8)
    def operand(pc, shift, width):
        word, = struct.unpack_from('<I', image, pc)
        mask = (1 << width) - 1
        struct.pack_into('<I', image, pc, word & ~(mask << shift))
        return (word >> shift) & mask
    increment = operand(0x9e0, 5, 16) | (operand(0x9e4, 5, 16) << 16)
    rotation = operand(0xa70, 10, 5)
    # ELF section-table bookkeeping and build ID may differ across rebuilds.
    image[40:48] = bytes(8)
    image[58:64] = bytes(6)
    image[0x280:0x294] = bytes(20)
    signature = hashlib.sha256(image + data[0xfd18:0x10010]).hexdigest()
    if signature == '2959e7df481f3adf9ca0a9ccb976bab57c0717741f0d50d8a142e27b8ddc5ca1':
        return seed, sentinel, increment, rotation
    return None


# Match the uploaded compiler layouts. Keep loader metadata, runtime calls,
# branches, formatting data, both loop bodies and operand registers covered.
def recover_rust(data):
    import hashlib
    if len(data) < 64:
        return None
    entry, = struct.unpack_from('<Q', data, 24)
    if entry == 0x8f00:
        profile = 'debug'
        text_end, rw_start, rw_end = 0x4fce4, 0x5da98, 0x60a10
        seed_at, add_at = (0x9778, 0x977c), (0x9cdc, 0x9ce0)
        expected = '5162a2b0050670fafb0bb80ce1d212225624c983cccad535ecbc2abc9cb1125f'
    elif entry == 0x8dc0:
        profile = 'release'
        text_end, rw_start, rw_end = 0x4d9c4, 0x4dbf0, 0x50a10
        seed_at, add_at = (0x9120, 0x9130), (0x912c, 0x9144)
        expected = '2bb7044fefd44d2e510dc87eace1743c4ca4716ee525d687f9632388bdbaf842'
    else:
        return None
    if len(data) < rw_end:
        return None
    image = bytearray(data[:text_end])
    image[40:48] = bytes(8)
    image[58:64] = bytes(6)
    # Both files have a single 20-byte GNU build ID in a PT_NOTE.
    note = image.find(bytes.fromhex('040000001400000003000000474e5500'), 64, 4096)
    if note < 0:
        return None
    image[note+16:note+36] = bytes(20)
    def field(pc, shift, width):
        word, = struct.unpack_from('<I', image, pc)
        mask = (1 << width) - 1
        struct.pack_into('<I', image, pc, word & ~(mask << shift))
        return (word >> shift) & mask
    def load_constant(pair):
        return field(pair[0], 5, 16) | (field(pair[1], 5, 16) << 16)
    seed = load_constant(seed_at)
    increment = load_constant(add_at)
    if profile == 'debug':
        rotation = field(0x9cc8, 5, 16) % 32
    else:
        first = field(0x9214, 10, 5)
        if first != field(0x9270, 10, 5):
            return None
        rotation = (-first) % 32
    signature = hashlib.sha256(image + data[rw_start:rw_end]).hexdigest()
    if signature == expected:
        return 'rust', profile, seed, increment, rotation
    return None


def recover_go(data):
    """Recognize the two verified Go Test 4 executable layouts."""
    import hashlib
    if len(data) < 64 or data[:6] != b'\x7fELF\x02\x01':
        return None
    entry, = struct.unpack_from('<Q', data, 24)
    if entry == 0x8d620:
        code_end = 0xa6ed4
        ro_start, ro_end, rw_end = 0xb0000, 0x160898, 0x179aa0
        seed_at, rotate_at, sub_at = 0xbab30, 0xa6a4c, 0xa6a5c
        expected = 'ade0866b96d5380b85b142c336bad531a1a72f30adab5a96233ef0a7349adb19'
    elif entry == 0x89f80:
        code_end = 0x941e4
        ro_start, ro_end, rw_end = 0xa0000, 0x163d50, 0x179af2
        seed_at, rotate_at, sub_at = 0xaa570, 0x93f38, 0x93f3c
        expected = '0e6aedd154eb74aea1ccfdaca78da48452ca3d799f01b764ae19a3a5e9d08716'
    else:
        return None
    if len(data) < rw_end:
        return None
    # Offsets above are file offsets. The hashed program headers fix their VA mapping.
    code = bytearray(data[:code_end])
    rodata = bytearray(data[ro_start:ro_end])
    sentinel, seed = struct.unpack_from('<QI', data, seed_at - 8)
    rodata[seed_at-8-ro_start:seed_at+4-ro_start] = bytes(12)
    def operand(pc, shift, width):
        word, = struct.unpack_from('<I', code, pc)
        mask = (1 << width) - 1
        struct.pack_into('<I', code, pc, word & ~(mask << shift))
        return (word >> shift) & mask
    rotation = operand(rotate_at, 10, 5)
    subtrahend = operand(sub_at, 5, 16) | (operand(sub_at+4, 5, 16) << 16)
    # Normalize section-table bookkeeping and the two build ID descriptors.
    code[40:48] = bytes(8)
    code[58:64] = bytes(6)
    code[0xf88:0xfdb] = bytes(83)
    code[0xfec:0x1000] = bytes(20)
    digest = hashlib.sha256(code)
    digest.update(rodata)
    digest.update(data[0x170000:rw_end])
    if digest.hexdigest() == expected:
        return 'go', sentinel, seed, (-subtrahend) & 0xffffffff, rotation
    return None

if __name__=='__main__':
    data = sys.stdin.buffer.read()
    mode = sys.argv[1]
    try:
        result = recover_rust(data) or recover_go(data)
        if result:
            pass
        elif mode == 'release':
            cpp = recover_cpp_release(data)
            result = ('cpp', *cpp) if cpp else recover(data, None)
        elif mode == 'cpp':
            result = recover_cpp(data)
        else:
            result = recover(data, int(mode))
    except (ValueError,IndexError,struct.error): result=None
    if result: print(*result)
