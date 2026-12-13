"""Onset only, nearest semitone and 50 ms tolerance, one-to-one matches.
Uses only trace (built in the same profile) and local test clips.
"""
from pathlib import Path
import json
import os
import subprocess
import numpy as np
import soundfile as sf

binary = Path('examples/trace.exe' if os.name == 'nt' else 'examples/trace')
exe = Path('target/release') / binary

def trace(x,rate,mode,guard):
    proc=subprocess.run([exe,str(rate),str(mode),str(guard)],input=np.r_[x,np.zeros(rate//2)].astype('<f4').tobytes(),capture_output=True,check=True)
    pairs=[(float(t),int(k)) for t,k,v in (line.split() for line in proc.stdout.splitlines()) if float(v)>0]
    return pairs, float(proc.stderr.decode().strip())

def measure(notes,pred,window=.05):
    ref=[(t,round(k)) for t,_,k in notes]
    delta=[]
    extra=[]
    for time,key in pred:
        delay,i=min(((abs(time-t),i) for i,(t,k) in enumerate(ref) if k==key),default=(100,0))
        if delay<=window:
            delta.append((time-ref[i][0])*1000);ref.pop(i)
        else: extra.append((time,key))
    return delta,extra,ref

def ghosts(rate):
    # Different synthesis from training: fixed partials, hard picked C major scale,
    # plus an unmuted open string 13 to 31 dB down, left after the intended pitch.
    seq=[60,62,64,65,67,69,71,72,71,69,67,65,64,62,60,57]*4
    x=np.zeros(round((len(seq)*.46+1)*rate));notes=[]
    def add(t,dur,k,amp):
        i=round(t*rate);tt=np.arange(round(dur*rate))/rate
        f=440*2**((k-69)/12);p=2*np.pi*f*tt
        wave=sum(a*np.sin(p*h+phase) for h,a,phase in [(1,1.,0),(2,.46,.6),(3,.36,1.),(4,.14,.1),(5,.08,.1)])
        x[i:i+len(tt)]+=amp*wave*np.minimum(1,tt*1700)*np.exp(-tt*2.5)*np.minimum(1,(dur-tt)*800)
    for i,k in enumerate(seq):
        t=.2+i*.46;add(t,.26,k,.12);notes.append((t,.26,k))
        ghost=[40,45,50,55][(i//4+i//16)%4];add(t+.235,.145,ghost,.12*10**(-[13,19,25,31][i%4]/20))
    return x,notes

if __name__=='__main__':
    import argparse
    parser=argparse.ArgumentParser()
    parser.add_argument('--debug',action='store_true')
    parser.add_argument('--exe',type=Path)
    parser.add_argument('--verbose',action='store_true')
    args=parser.parse_args()
    exe = args.exe or (Path('target/debug') / binary if args.debug else exe)
    x,notes=ghosts(48000)
    cases=[('Leakage',x,48000,notes)]
    for fn in sorted(Path('work/guitarset').glob('*.wav')):
        if not fn.with_suffix('.json').exists():continue
        y,sr=sf.read(fn);cases.append((fn.stem,y,sr,json.loads(fn.with_suffix('.json').read_text())))
    for title,x,sr,notes in cases:
        print(f'{title}: {len(notes)} notes / {len(x)/sr:.1f} s / {sr} Hz')
        for mode,guard in [(0,0),(0,62),(0,90),(1,62)]:
            pred,cpu=trace(x,sr,mode,guard);d,extra,missing=measure(notes,pred)
            print(f'  {mode}/{guard:2d} TP {len(d):3d} extra {len(extra):3d} miss {len(missing):3d}  P {len(d)/max(len(pred),1):.3f} R {len(d)/len(notes):.3f} delay median {np.median(d) if d else np.nan:5.1f} ms  RTF {cpu:.2f}%')
            if args.verbose and guard==62 and mode==0:
                print(' ref',[(round(t,3),round(k)) for t,_,k in notes[:30]],'\n got',pred[:30]);print(' extra',extra[:18])
