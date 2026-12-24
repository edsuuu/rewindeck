# Protótipo descartável: codificador H.264 mínimo (I_PCM + P_Skip) para testes.
import sys
W_MB,H_MB,GOP=4,3,30
class BW:
    def __init__(s): s.b=[]
    def u(s,n,v):
        for i in range(n-1,-1,-1): s.b.append((v>>i)&1)
    def ue(s,v):
        v+=1; n=v.bit_length(); s.u(n-1,0); s.u(n,v)
    def se(s,v): s.ue(2*v-1 if v>0 else -2*v)
    def align(s):
        while len(s.b)%8: s.b.append(0)
    def raw(s,data):
        assert len(s.b)%8==0
        for x in data: s.u(8,x)
    def trailing(s): s.b.append(1); s.align()
    def bytes(s):
        assert len(s.b)%8==0
        return bytes(int(''.join(map(str,s.b[i:i+8])),2) for i in range(0,len(s.b),8))
def nal(ref,typ,rbsp):
    out=bytearray([0,0,0,1,(ref<<5)|typ]); z=0
    for x in rbsp:
        if z>=2 and x<=3: out.append(3); z=0
        out.append(x); z=z+1 if x==0 else 0
    return bytes(out)
def sps():
    w=BW(); w.u(8,66); w.u(8,0xC0); w.u(8,30); w.ue(0); w.ue(0); w.ue(2); w.ue(1); w.u(1,0)
    w.ue(W_MB-1); w.ue(H_MB-1); w.u(1,1); w.u(1,1); w.u(1,0); w.u(1,0); w.trailing(); return nal(3,7,w.bytes())
def pps():
    w=BW(); w.ue(0); w.ue(0); w.u(1,0); w.u(1,0); w.ue(0); w.ue(0); w.ue(0); w.u(1,0); w.u(2,0)
    w.se(0); w.se(0); w.se(0); w.u(1,1); w.u(1,0); w.u(1,0); w.trailing(); return nal(3,8,w.bytes())
def mb_codigo(v16):
    y=bytearray(256)
    for bit in range(16):
        on=(v16>>(15-bit))&1; cx,cy=bit%4,bit//4
        for py in range(4):
            for px in range(4): y[(cy*4+py)*16+cx*4+px]=235 if on else 16
    return bytes(y)+bytes([128])*128
def mb_fundo(i): return bytes([40+i*12])*256+bytes([128])*128
def quadro(n):
    idr=(n%GOP==0); w=BW(); w.ue(0)
    cod=[mb_codigo(n>>16), mb_codigo(n&0xFFFF)]
    if idr:
        w.ue(7); w.ue(0); w.u(4,0); w.ue((n//GOP)%65536); w.u(1,0); w.u(1,0); w.se(0); w.ue(1)
        for i in range(W_MB*H_MB):
            w.ue(25); w.align(); w.raw(cod[i] if i<2 else mb_fundo(i))
        w.trailing(); return nal(3,5,w.bytes()), True
    w.ue(5); w.ue(0); w.u(4,(n%GOP)%16); w.u(1,0); w.u(1,0); w.u(1,0); w.se(0); w.ue(1)
    for i in range(2):
        w.ue(0); w.ue(30); w.align(); w.raw(cod[i])
    w.ue(W_MB*H_MB-2); w.trailing(); return nal(2,1,w.bytes()), False
if __name__=='__main__':
    n0,n1,out=int(sys.argv[1]),int(sys.argv[2]),sys.argv[3]
    with open(out,'wb') as f:
        for n in range(n0,n1):
            d,idr=quadro(n)
            if idr: f.write(sps()+pps())
            f.write(d)
