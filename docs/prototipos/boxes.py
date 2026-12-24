import sys,struct
def boxes(path, limit=14):
    out=[]; f=open(path,'rb'); f.seek(0,2); end=f.tell(); pos=0
    while pos+8<=end:
        f.seek(pos); h=f.read(16)
        size,typ=struct.unpack('>I4s',h[:8]); hdr=8
        if size==1: size=struct.unpack('>Q',h[8:16])[0]; hdr=16
        elif size==0: size=end-pos
        out.append((typ.decode('latin1'),pos,size,hdr))
        if size<8: break
        pos+=size
    return out,end
for p in sys.argv[1:]:
    b,end=boxes(p)
    print(p, 'bytes',end, 'nboxes',len(b))
    for t,pos,size,hdr in b[:8]: print('   ',t,pos,size,'hdr',hdr)
    if len(b)>8:
        print('    ...')
        for t,pos,size,hdr in b[-3:]: print('   ',t,pos,size,'hdr',hdr)
    from collections import Counter
    print('    tipos',dict(Counter(t for t,_,_,_ in b)))
