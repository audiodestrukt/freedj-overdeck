"""How fast the deck answered: reads deck0.wav and events.csv from an
`overdeck render` of lat.toml.  python3 analyse.py OUT-DIR"""
import sys, wave, numpy as np, csv
d=sys.argv[1]
sr=48000
# 32-bit float WAV: wave can't read format 3 headers, read raw
raw=open(f'{d}/deck0.wav','rb').read()
i=raw.index(b'data'); n=int.from_bytes(raw[i+4:i+8],'little')
x=np.frombuffer(raw[i+8:i+8+n],dtype='<f4').reshape(-1,2)[:,0]
ev=[(int(r['frame']),int(r['param']),float(r['value'])) for r in csv.DictReader(open(f'{d}/events.csv'))]
PLAY,PITCH,TOUCH,PLAT=3443508,106677056,110550847,1653781138
ms=lambda f: f/sr*1000
loud=np.abs(x)>0.02
def first_after(f): 
    j=np.argmax(loud[f:]); return f+j if loud[f+j] else None
start=[f for f,p,v in ev if p==PLAY and v==1][0]; pause=[f for f,p,v in ev if p==PLAY and v==0][0]
s=first_after(start); print(f'PLAY -> sound:      {ms(s-start):6.1f} ms')
# onsets: rising edges of loud after >5 ms quiet
idx=np.flatnonzero(loud); on=[idx[0]]+[b for a,b in zip(idx,idx[1:]) if b-a>int(0.005*sr)]
on=np.array(on)
pf=[f for f,p,v in ev if p==PITCH and v>0.9][0]
seg=on[(on>pf-int(0.3*sr))&(on<pause)]
ioi=np.diff(seg)
base=np.median(ioi[:5]); 
k=np.argmax(ioi<base*0.95)
print(f'pitch +16 %:        IOI {ms(base):.2f} -> {ms(np.median(ioi[k+3:k+40])):.2f} ms; first short interval starts {ms(seg[k]-pf):6.1f} ms after the move (the change lands inside it, so latency is between {ms(seg[k]-pf):.1f} and {ms(seg[k+1]-pf):.1f} ms)')
last=pause+np.flatnonzero(loud[pause:pause+sr])[-1] if loud[pause:pause+sr].any() else pause
print(f'PLAY (pause) -> silent: {ms(last-pause):6.1f} ms')
jog=[f for f,p,v in ev if p==PLAT][0]
j=first_after(jog); print(f'jog (paused) -> sound: {ms(j-jog):6.1f} ms' if j else 'jog: no sound')
