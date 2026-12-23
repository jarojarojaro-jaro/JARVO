"""Jarvo 16-bit: pozy z tego katalogu (128 × 128, jednolite tło) → hq/web/src/37-budynek-postac.js.

Atlas ma wspólną paletę i warstwy: głowa bez oczu, oczy i sylwetka w każdej pozie. Nowa poza: plik PNG z tą samą głową
w tym samym miejscu i nazwa w POZY. ZLOZONE to klatki ruchu ręki (96 × 118, bez głowy) ułożone z pikseli gotowego atlasu:
mają już jego paletę, więc wchodzą bez zmian i nie ruszają kolorów pozostałych. Uruchomienie: python3 hq/web/postac/warstwy.py (Pillow).
"""
import base64
import io
import json
from collections import deque
from pathlib import Path
from PIL import Image
K = Path(__file__).parent; N = 128
POZY=["luz","wskazuje","trzyma","macha","macha2","radosc","biodro"]
ZLOZONE=["kieszenie","wyjmuje","lokiec","unosi","wciska"]      # sięganie do włącznika: między „unosi” a „wciska” stoi „wskazuje”
def d2(a,b): return sum((i-j)**2 for i,j in zip(a,b))
def wytnij(im):
    q=im.load(); n=[q[x,y] for x,y in((1,1),(126,1),(1,126),(126,126),(8,64),(120,14))]; bg=tuple(sorted(c[k] for c in n)[3] for k in range(3))
    m=[[0]*N for _ in range(N)]; Q=deque((x,y) for x in range(N) for y in range(N) if x in(0,N-1) or y in(0,N-1))
    while Q:
        x,y=Q.popleft()
        if not(0<=x<N and 0<=y<N) or m[y][x] or d2(q[x,y],bg)>=36**2: continue
        m[y][x]=1; Q.extend(((x+1,y),(x-1,y),(x,y+1),(x,y-1)))
    odw=set()
    for y in range(N):
        for x in range(N):
            if m[y][x] or (x,y) in odw or d2(q[x,y],bg)>=16**2: continue
            g=set(); st=[(x,y)]
            while st:
                i,j=st.pop()
                if (i,j) in g or not(0<=i<N and 0<=j<N) or m[j][i] or d2(q[i,j],bg)>=20**2: continue
                g.add((i,j)); st+=[(i+1,j),(i-1,j),(i,j+1),(i,j-1)]
            odw|=g
            if len(g)>=5:
                for i,j in g: m[j][i]=1
    for _ in range(1):      # jasna obwódka po JPEG
        z=[(x,y) for y in range(1,N-1) for x in range(1,N-1) if not m[y][x] and d2(q[x,y],bg)<64**2 and q[x,y][2]>q[x,y][0]+6 and m[y-1][x]+m[y+1][x]+m[y][x-1]+m[y][x+1]>=1]
        for x,y in z: m[y][x]=1
    o=Image.new("RGBA",(N,N)); r=o.load()
    for y in range(N):
        for x in range(N):
            if not m[y][x]: r[x,y]=(*q[x,y],255)
    # zostaje największa bryła i większe wyspy
    odw=set()
    for y in range(N):
        for x in range(N):
            if (x,y) in odw or not r[x,y][3]: continue
            g=[]; st=[(x,y)]; odw.add((x,y))
            while st:
                i,j=st.pop(); g.append((i,j))
                for a in(-1,0,1):
                    for b in(-1,0,1):
                        u=(i+a,j+b)
                        if 0<=u[0]<N and 0<=u[1]<N and u not in odw and r[u][3]: odw.add(u); st.append(u)
            if len(g)<12:
                for u in g: r[u]=(0,0,0,0)
    return o
def domknij(im):
    """Ciemny kontur wokół całej sylwetki: jasny piksel na skraju dostaje obok siebie piksel konturu."""
    r=im.load(); W,H=im.size; nowe=[]
    for y in range(H):
        for x in range(W):
            c=r[x,y]
            if not c[3] or .3*c[0]+.59*c[1]+.11*c[2]<44: continue
            nowe+=[(x+i,y+j) for i,j in((1,0),(-1,0),(0,1),(0,-1)) if 0<=x+i<W and 0<=y+j<H and not r[x+i,y+j][3]]
    for u in nowe: r[u]=(0x0A,0x0D,0x14,255)
    return im


if __name__=="__main__":
    S={p:domknij(wytnij(Image.open(K/f"{p}.png").convert("RGB"))) for p in POZY}
    B=S["luz"]; b=B.load()
    SZYJA, NOGI = 58, 103
    # głowa: maska ze wzoru, bez oczu
    gl=Image.new("RGBA",(N,N)); g=gl.load()
    for y in range(SZYJA):
        for x in range(N): g[x,y]=b[x,y]
    lim=lambda c: c[3] and c[1]>44 and c[1]>c[0]*1.16 and c[1]>c[2]*1.3
    ek=[(x,y) for y in range(25,51) for x in range(50,88) if lim(b[x,y])]
    jasne=[(x,y) for x,y in ek if b[x,y][1]>190]; sr=(min(x for x,_ in jasne)+max(x for x,_ in jasne))/2
    L=[p for p in jasne if p[0]<sr-4]; P=[p for p in jasne if p[0]>=sr-4]; bb=lambda q:(min(x for x,_ in q),min(y for _,y in q),max(x for x,_ in q)+1,max(y for _,y in q)+1)
    print("oko L",bb(L),"oko P",bb(P)); oc=Image.new("RGBA",(N,N)); o=oc.load()
    bl=lambda x,y,q,m:q[0]-m<=x<q[2]+m and q[1]-m<=y<q[3]+m
    ek=[(x,y) for x,y in ek if (bl(x,y,bb(L),1) or bl(x,y,bb(P),1)) and b[x,y][1]>70]; E={(x,y) for y in range(N) for x in range(N) if bl(x,y,bb(L),2) or bl(x,y,bb(P),2)}
    for u in ek: o[u]=b[u]
    for y in range(N):           # szkło pod oczami: rozciągnięte między brzegami dziury
        xs=[x for x in range(N) if (x,y) in E]
        while xs:
            a=xs[0]; k=a
            while (k+1,y) in E: k+=1
            u,v=b[a-1,y],b[k+1,y]; ciem=lambda c:sum(c[:3])<190
            if not ciem(v): v=u if ciem(u) else (14,17,27,255)
            if not ciem(u): u=v
            for x in range(a,k+1): t=(x-a+1)/(k-a+2); g[x,y]=(*[round(u[i]+(v[i]-u[i])*t) if i!=1 else min(round(u[1]+(v[1]-u[1])*t),round((u[2]+(v[2]-u[2])*t)*.95)) for i in range(3)],255)
            xs=[x for x in xs if x>k]
    C={}
    for p,s in S.items():
        c=s.copy(); q=c.load()
        for y in range(N):
            for x in range(N):
                if y<SZYJA and b[x,y][3]: q[x,y]=(0,0,0,0)     # głowa osobno
                elif y>=NOGI: q[x,y]=b[x,y]                      # nogi te same w każdej pozie
        # resztki głowy z innej próby: piksele tuż przy masce głowy, których nie ma w dłoni
        for _ in range(2):
            z=[(x,y) for y in range(SZYJA) for x in range(1,N-1) if q[x,y][3] and sum(1 for i in(-1,0,1) for j in(-1,0,1) if 0<=y+j<N and q[x+i,y+j][3])<=3]
            for u in z: q[u]=(0,0,0,0)
        C[p]=c
    W={"glowa":gl,"oczy":oc,**C}; x0=min(i.getbbox()[0] for i in W.values()); y0=min(i.getbbox()[1] for i in W.values()); x1=max(i.getbbox()[2] for i in W.values()); y1=max(i.getbbox()[3] for i in W.values())
    w,h=x1-x0,y1-y0; kol=5; naz=list(W); A=Image.new("RGBA",(w*kol,h*((len(naz)+kol-1)//kol)))
    for n,k in enumerate(naz): A.paste(W[k].crop((x0,y0,x1,y1)),((n%kol)*w,(n//kol)*h))
    a=A.split()[3]; R=A.convert("RGB").quantize(48,method=Image.MEDIANCUT,kmeans=4,dither=Image.NONE).convert("RGBA"); R.putalpha(a)
    r=R.load()
    for y in range(R.height):
        for x in range(R.width):
            c=r[x,y]
            if c[3] and c[1]>228 and c[2]<130 and c[0]<215: r[x,y]=(0xB8,0xFF,0x3D,255)
            elif not c[3]: r[x,y]=(0,0,0,0)
    pelny=Image.new("RGBA",(w*kol,h*((len(naz)+len(ZLOZONE)+kol-1)//kol))); pelny.paste(R,(0,0))
    for k in ZLOZONE:
        n=len(naz); naz.append(k); pelny.paste(Image.open(K/f"{k}.png").convert("RGBA"),((n%kol)*w,(n//kol)*h))
    R=pelny; buf=io.BytesIO(); R.save(buf,"WEBP",lossless=True,quality=100,method=6)
    m={"w":w,"h":h,"kolumny":kol,"klatki":naz,"oko_l":[bb(L)[0]-x0,bb(L)[1]-y0,bb(L)[2]-x0,bb(L)[3]-y0],"oko_p":[bb(P)[0]-x0,bb(P)[1]-y0,bb(P)[2]-x0,bb(P)[3]-y0],"szyja":SZYJA-y0,"antena":11,"srodek":47,"dlon":[80,60]}
    (K.parent/"src/37-budynek-postac.js").write_text("// Jarvo 16-bit: atlas warstw postaci (WebP bez strat) i miejsca, których szuka 37-budynek.js. Składa go\n"
        "// hq/web/postac/warstwy.py; pola: rozmiar klatki, kolejność klatek, ramki oczu, linia szyi, dół anteny i środek stóp w pikselach klatki.\n"
        "const BUD_POSTAC = "+json.dumps(m,ensure_ascii=False)+";\nBUD_POSTAC.obraz = \"data:image/webp;base64,"+base64.b64encode(buf.getvalue()).decode()+"\";\n")
    print(m,len(buf.getvalue()),"bajtów")
