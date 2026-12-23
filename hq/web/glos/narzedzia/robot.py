"""robot.py WE.mp3 WY.mp3 STYL: własny głos robota Jarva. Wymowa zostaje z nagrania, ton i barwę robi maszyna (WORLD)."""
import sys,subprocess,warnings; warnings.filterwarnings("ignore")
import numpy as np, pyworld as pw, soundfile as sf
from scipy.signal import butter,sosfilt,fftconvolve,resample_poly
FS=44100
def wczytaj(p):
    d=subprocess.run(["ffmpeg","-v","error","-i",p,"-ac","1","-ar",str(FS),"-f","f32le","-"],capture_output=True,check=True).stdout
    x=np.frombuffer(d,np.float32).astype(np.float64); return x/np.abs(x).max()*.9
def filtr(x,typ,f,o=2): return sosfilt(butter(o,f,typ,fs=FS,output="sos"),x)
def norm(x,s=.85): return x/ (np.abs(x).max()+1e-9)*s
def analiza(x):
    f0,t=pw.harvest(x,FS,f0_floor=60,f0_ceil=400,frame_period=5); return f0,pw.cheaptrick(x,f0,t,FS),pw.d4c(x,f0,t,FS)
SKALY={"moll":[0,3,5,7,10],"kwint":[0,7],"chrom":list(range(12))}
def schodki(f0,baza,skala,trzymaj=70):
    """ton skacze po dźwiękach skali i trzyma każdy co najmniej `trzymaj` ms; kontur zdania (pytanie w górę) zostaje"""
    g=f0.copy(); v=f0>0
    if not v.any(): return g
    sr=np.median(f0[v]); pol=12*np.log2(np.where(v,f0,sr)/sr); sk=[n+12*o for o in range(-3,4) for n in SKALY[skala]]
    cel=np.array([min(sk,key=lambda n:abs(n-p)) for p in pol],float); k=int(trzymaj/5); ost=None; licz=0
    for i in range(len(g)):
        if not v[i]: ost=None; continue
        if ost is None or (cel[i]!=ost and licz>=k): ost=cel[i]; licz=0
        licz+=1; g[i]=baza*2**(ost/12)
    return g
def formanty(sp,k):
    n=sp.shape[1]; i=np.clip(np.arange(n)/k,0,n-1); a=np.floor(i).astype(int); b=np.minimum(a+1,n-1); w=i-a; return sp[:,a]*(1-w)+sp[:,b]*w
def synt(f0,sp,ap): return pw.synthesize(f0,np.ascontiguousarray(sp),np.ascontiguousarray(ap),FS,5)
def grzebien(x,ms,g,n=6):
    y=x.copy(); d=int(ms*FS/1000)
    for i in range(1,n): y[d*i:]+=x[:-d*i]*g**i
    return y
def poglos(x,s=.25,mix=.12):
    r=np.random.default_rng(7); n=int(s*FS); h=r.standard_normal(n)*np.exp(-np.arange(n)/(n/5)); h=filtr(h,"highpass",500); h/=np.sqrt((h**2).sum()); return x+mix*fftconvolve(x,h)[:len(x)]
def krusz(x,bity,fs2):
    k=int(FS/fs2); y=np.repeat(x[::k],k)[:len(x)]; q=2**(bity-1); return np.round(y*q)/q
def pisk(nuty,ms=55,typ="kwadrat",g=.12):
    w=[]
    for f in nuty:
        t=np.arange(int(ms*FS/1000))/FS; s=np.sign(np.sin(2*np.pi*f*t)) if typ=="kwadrat" else np.sin(2*np.pi*f*t); w.append(s*np.minimum(1,np.minimum(t/.004,(t[-1]-t)/.012))*g)
    return np.concatenate(w)
def vocoder(mod,nos,pasm=28):
    fr=np.geomspace(110,9000,pasm+1); y=np.zeros_like(mod)
    for a,b in zip(fr[:-1],fr[1:]):
        m=filtr(mod,"bandpass",[a,b]); e=np.sqrt(np.maximum(filtr(m**2,"lowpass",45),0)); y+=filtr(nos,"bandpass",[a,b])*e
    return y
def pila(f0,n):
    f=np.interp(np.arange(n)/FS,np.arange(len(f0))*.005,f0); p=np.cumsum(f)/FS; return 2*(p%1)-1
def zrob(x,styl):
    f0,sp,ap=analiza(x); n=len(x); gl=lambda y:np.pad(y,(0,max(0,n-len(y))))[:n]; v=f0>0
    if styl=="maszyna":      # spokojna sztuczna inteligencja: równy ton, metaliczny pogłos, cicha oktawa niżej
        f=schodki(f0,98,"moll",90); a=ap*.35; y=gl(synt(f,sp,a)); o=gl(synt(f*.5,sp,a)); y=norm(y)+.35*norm(o); y=grzebien(y,4.6,.42,5); y=poglos(norm(y),.45,.16); return np.concatenate([pisk([587,880],60,"sinus",.1),np.zeros(3000),norm(filtr(y,"highpass",85))])
    if styl.startswith("poklad"):   # wybór JARO 23.12: komputer pokładowy, ale żywy. poklad:0.5 = połowa tonu ze schodków, połowa z nagrania
        u=float(styl.split(":")[1]) if ":" in styl else .55; q=schodki(f0,98,"moll",90); sr=np.median(f0[v]); nat=np.where(v,98*(np.where(v,f0,sr)/sr),0)
        f=np.where(v,np.exp(u*np.log(np.maximum(q,1))+(1-u)*np.log(np.maximum(nat,1))),0)
        a=np.clip(ap*(.35+.45*(1-u)),0,1); y=norm(gl(synt(f,sp,a))); o=norm(gl(synt(f*.5,sp,a)))
        # śmiech, oddech i chrząknięcie nie mają tonu: tam zostaje nagranie, inaczej maszyna robi z nich szum
        w=np.interp(np.arange(n),np.arange(len(v))*FS*.005,filtr(v.astype(float),"lowpass",800) if False else np.convolve(v.astype(float),np.ones(9)/9,"same")); y=y*w+.55*norm(x)*(1-w)+.3*o*w
        y=grzebien(norm(y),4.6,.36*(.6+.4*u),5); y=poglos(norm(y),.4,.13); return norm(filtr(y,"highpass",85))
    if styl=="piksel":       # robot z gry: ton skacze jak w chiptune, lekko skruszony dźwięk, piknięcia
        f=schodki(f0,131,"moll",60); y=norm(gl(synt(f,formanty(sp,1.08),ap*.15))); k=norm(pila(f,n)*(np.interp(np.arange(n),np.arange(len(v))*FS*.005,v.astype(float)))); y=.75*y+.45*norm(vocoder(x,np.sign(k)*.6+k*.4,24)); y=krusz(norm(filtr(y,"lowpass",7000)),7,14700); return np.concatenate([pisk([523,784,1047],45,"kwadrat",.09),np.zeros(2500),norm(filtr(y,"highpass",120)),pisk([1047,784],40,"kwadrat",.06)])
    if styl=="akord":        # vocoder: głos gra akordem syntezatora
        f=schodki(f0,110,"kwint",120); s=np.random.default_rng(3).standard_normal(n)*.18; nos=sum(pila(f*r,n)*g for r,g in((1,1),(1.004,.8),(1.5,.55),(2,.5),(.5,.7)))+s; y=norm(vocoder(x,nos,32)); d=norm(gl(synt(f,sp,ap*.2))); y=.8*y+.5*d; return norm(poglos(filtr(y,"highpass",90),.5,.18))
    if styl=="helm":         # Jarvo mówi przez głośnik w hełmie: monotonnie, blisko, z trzaskiem przekaźnika
        f=schodki(f0,104,"chrom",45); f=np.where(f>0,104*(f/104)**.6,0); y=norm(gl(synt(f,formanty(sp,.95),ap*.3))); y=np.tanh(2.2*y); y=filtr(filtr(y,"highpass",260,3),"lowpass",4200,3); y=grzebien(y,2.3,.38,4); t=np.arange(n)/FS; y=y*(1+.22*np.sin(2*np.pi*52*t)); z=np.random.default_rng(1).standard_normal(500)*np.exp(-np.arange(500)/60)*.25; return np.concatenate([z,norm(poglos(y,.12,.12)),z*.7])
    if styl=="kapitan":      # duży, głęboki robot
        f=schodki(f0,73,"moll",100); y=norm(gl(synt(f,formanty(sp,.86),ap*.4))); o=norm(gl(synt(f*1.5,formanty(sp,.9),ap*.3))); y=y+.25*o; y=np.tanh(1.6*grzebien(y,6.1,.35,4)); return norm(poglos(filtr(y,"highpass",55),.6,.17))
x=wczytaj(sys.argv[1]); y=zrob(x,sys.argv[3]); sf.write(sys.argv[2]+".wav",y,FS)
subprocess.run(["ffmpeg","-v","error","-y","-i",sys.argv[2]+".wav","-af",("highshelf=f=2300:g=5,equalizer=f=3300:t=q:w=1:g=2," if sys.argv[3].startswith("poklad") else "")+"loudnorm=I=-16:TP=-1.5","-ac","1","-ar","44100","-b:a","96k",sys.argv[2]],check=True); subprocess.run(["rm",sys.argv[2]+".wav"])
