"""Contrasting playing styles, not training data. Run from the crate root."""
import argparse
from pathlib import Path
import numpy as np
import score

SR = 48000
OPEN = [40, 45, 50, 55, 59, 64]


def string(k, seconds, attack=0.0013, pick=0.0, rng=None, decay=2.3):
    # Deliberately NOT the synthesizer in tools/gestures.py. Match the first
    # 100 ms RMS, not just nominal amplitude. Only the envelope & pick differ.
    t = np.arange(round(seconds * SR)) / SR
    phase = t * 2 * np.pi * 440 * 2**((k-69)/12)
    wave = sum(a*np.cos(h*phase+0.9*h**2) for h,a in
               [(1,1.),(2,.61),(3,.44),(4,.21),(5,.22),(7,.13),(9,.06)])
    wave *= np.clip(t/attack, 0, 1)*np.exp(-t*decay)
    wave *= np.minimum(1, (seconds-t)/.003)
    if pick:
        wave += pick*np.exp(-t/.002)*rng.normal(size=len(t))
    return wave / np.sqrt(np.mean(wave[:4800]**2))


def add(x, t, wave, gain):
    i = round(SR*t)
    x[i:i+len(wave)] += wave*gain


def pairs(rng, ring, pluck, overlap):
    # Each row is a fretted note followed by the corresponding open string.
    # Leakage and deliberately picked variants have identical notes, timings,
    # levels and durations. A held second string tests attacks over a sustain.
    count = 6*4*2
    x = np.zeros(round((count*.65+.4)*SR))
    refs, trials = [], []
    for i in range(count):
        t=.2+i*.65
        key=OPEN[i%6]
        db=[-6,-12,-18,-24][(i//6)%4]
        first=key+(3 if i<24 else 5)
        start=t+.218
        gain=.1*10**(db/20)
        add(x,t,string(first,.22),.1)
        refs.append((t,.22,first))
        if overlap:
            other=OPEN[(i+3)%6]
            add(x,t+.012,string(other,.425),.045)
            refs.append((t+.012,.425,other))
        noise=rng.normal()
        attack=.0015 if pluck else .028+.004*np.tanh(noise)
        if ring: attack=.0015
        wave=string(key,.18,attack,.5 if pluck else 0.,np.random.default_rng(202+i))
        add(x,start,wave,gain)
        trials.append((start,key,db))
        if pluck: refs.append((start,.18,key))
    return x,refs,trials


def changes():
    # No deliberate gap between chords. Include repeated strums & shared notes.
    shapes=[[40,47,52,56,59,64],[41,48,53,57,60,65],[43,50,55,59,62,67],[45,52,57,60,64,69]]
    x=np.zeros(8*SR);refs=[]
    for i in range(16):
        for j,key in enumerate(shapes[(i//2)%4]):
            t=.1+i*.45+j*.019
            add(x,t,string(key,.449),.043)
            refs.append((t,.449,key))
    return x,refs


def steps():
    x=np.zeros(9*SR);refs=[]
    for i in range(48):
        t=.1+i*.17
        key=round(50+(i%8))
        add(x,t,string(key,.17),.1)
        refs.append((t,.17,key))
    return x,refs


def roll(hz):
    x=np.zeros(6*SR);refs=[]
    for i in range(5*hz):
        t=.1+i/hz
        key=57
        add(x,t,string(key,1/hz),.11)
        refs.append((t,1/hz,key))
    return x,refs


def varied(style, overlap):
    """Continuous strength, timing within the attack, pick and level ranges.

    'smooth' and 'abrupt leak' cannot be distinguished just by semantics.
    A smooth, noiseless attack here represents the limiting case of a desired
    fingered note without audible pick noise, not a model of a real finger.
    """
    rng = np.random.default_rng(8735)
    x = np.zeros(SR * 74)
    trials = []
    for i in range(96):
        t = i * .76 + .1
        k = OPEN[i % 6]
        start = t + .228
        gain = 10 ** (rng.uniform(-29, -15) / 20)
        level = gain * 10 ** (rng.uniform(-21, -7) / 20)
        add(x, t, string(k + int(rng.integers(1, 8)), .23, .002), gain)
        u, v = rng.random(2)
        rise = rng.uniform(.001, .005)
        noise = {'soft': .10 + .20*v, 'firm': .35 + .35*v,
                 'leak': .08*v, 'smooth': 0.}[style]
        if style == 'leak' and u < .6:
            rise += .014
        if overlap:
            add(x, t+.015, string(OPEN[(i+2) % 6], .46, .002), .44*gain)
        wave = string(k, .19, rise, noise, np.random.default_rng(504 + i))
        add(x, start, wave, level)
        trials.append((start, k))
    x += rng.normal(0, .0002, len(x))
    return x, trials


def run(guard, mode):
    for overlap in (False,True):
        for ring,pluck,title in [(False,True,'picked'),(False,False,'resonance'),(True,False,'fast release')]:
            x,refs,trials=pairs(np.random.default_rng(229),ring,pluck,overlap)
            pred,_=score.trace(x,SR,mode,guard)
            found=[db for t,k,db in trials if any(n==k and abs(ts-t)<=.05 for ts,n in pred)]
            later=sum(any(n==k and .05<ts-t<.21 for ts,n in pred) for t,k,db in trials)
            delta, extra, _ = score.measure(refs, pred)
            by_level = [found.count(db) for db in [-6,-12,-18,-24]]
            print(f'{title:13s} sustain {int(overlap)}  <=50ms {len(found):2d}/48   '
                  f'{by_level}  late {later}  all notes {len(delta)}/{len(refs)} extra {len(extra)}')
    for name,(x,refs) in [('chords',changes()),('steps',steps()),*[(f'roll{h}',roll(h)) for h in (6,10,14)]]:
        pred,_=score.trace(x,SR,mode,guard)
        d,extra,missing=score.measure(refs,pred)
        print(f'{name:10s} TP {len(d)}/{len(refs)} extra {len(extra)} miss {len(missing)} delay {np.round(np.percentile(d,[50,90,99]),1) if d else None}')


if __name__=='__main__':
    parser=argparse.ArgumentParser()
    parser.add_argument('--exe',type=Path,default=score.exe)
    parser.add_argument('--mode',type=int,default=0)
    parser.add_argument('--guard',type=float,default=62.)
    parser.add_argument('--varied', action='store_true', help='also vary attack strength and input level')
    args=parser.parse_args()
    score.exe=args.exe
    run(args.guard,args.mode)
    if args.varied:
        for overlap in (False, True):
            for style in ('firm', 'soft', 'smooth', 'leak'):
                x, trials = varied(style, overlap)
                pred, _ = score.trace(x, SR, args.mode, args.guard)
                found = sum(any(k == n and abs(ts-t) <= .05 for ts, n in pred) for t, k in trials)
                late = sum(any(k == n and .05 < ts-t < .22 for ts, n in pred) for t, k in trials)
                print(f'varied {style:7s} sustain {int(overlap)}  <=50ms {found:2d}/96  late {late}')
