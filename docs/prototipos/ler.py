import sys
W,H=64,48
d=sys.stdin.buffer.read(); n=len(d)//(W*H); ids=[]
for k in range(n):
    fr=d[k*W*H:(k+1)*W*H]; v=0
    for mb in range(2):
        for bit in range(16):
            cx,cy=bit%4,bit//4; x=mb*16+cx*4+2; y=cy*4+2
            v=(v<<1)|(1 if fr[y*W+x]>128 else 0)
    ids.append(v)
fundo=[d[k*W*H+20*W+40] for k in range(n)]
print('quadros',n,'primeiro',ids[:3],'ultimo',ids[-3:],'em_ordem',ids==list(range(ids[0],ids[0]+n)),'fundo_ok',all(x==fundo[0] for x in fundo), fundo[0])
