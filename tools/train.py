"""Offline trainer for the tiny pitch/intent network. No recordings or downloads.

Python + numpy + CPU PyTorch only for retraining, *not* for building/running
PickWeave. Port of the feature transform: src/spectrum.rs.
"""
import argparse
import time
from pathlib import Path
import numpy as np
import torch
from torch import nn

FS, N, LOW, KEYS = 12000, 2048, 36, 53
SIDE = [.25, 1/3, .5, 2/3, .75, 4/3, 1.5, 5/3, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5, 8.5]
keys = np.arange(LOW, LOW+KEYS)
hz = lambda k: 440*2**((k-69)/12)


def features(signal):
    # Time runs backwards, from newest to oldest sample; no future samples.
    out = []
    f = hz(keys)[:, None]
    for length, edge in [(324, 48), (816, 96)]:
        t = np.arange(length)
        window = np.sin(np.pi/2 * np.minimum((t+1)/edge, (length-t)/(length-edge)))**2
        spec = np.abs(np.fft.rfft(signal[:, :length]*window, n=N))
        spec /= np.maximum(spec.max(axis=1, keepdims=True), 1.e-6)
        h = (f*np.arange(1,9))[:, :, None]
        d = np.maximum(.047*h, .6*FS/length)
        q = np.c_[(h+d*np.arange(-2,3)).reshape(KEYS,-1), f*SIDE]
        r = np.where((q>=40)&(q<5200), q*N/FS, 0)
        i = r.astype(int)
        a = spec[:,i]+(spec[:,i+1]-spec[:,i])*(r-i)
        out.append(np.sqrt(a)*(r>0))
    return np.concatenate([*out, np.broadcast_to((keys[:,None]-60)/26,(len(signal),KEYS,1)),
                           np.ones((len(signal),KEYS,1))],2).astype('f')


def synth(rng, n):
    # Attacks, decay tails, partially damped open strings, resonances, pick/fret
    # noise and up to six pitched strings. Some ghosts are physically real notes.
    rnd = lambda *shape: rng.random((n, *shape)).astype('f')
    t = np.arange(816,dtype='f')[None,:]/FS
    target = np.zeros((n,KEYS,2),'f')
    mix = np.zeros((n,816),'f')
    rows = np.arange(n)
    voices = rng.choice([0,1,2,3,4,5,6],n,p=[.06,.43,.2,.16,.08,.05,.02])
    base = rng.integers(38,73,n)
    age = np.where(rnd()<.57,.007+rnd()*.055,.067+rnd()*.26)
    for v in range(7):
        if v==0:
            key = np.where(rnd()<.55,base,rng.integers(LOW,LOW+KEYS,n))
            base = key
        elif v<6:
            key = np.where(rnd()<.56,base+rng.choice([-12,-7,-5,3,4,5,7,9,12,16,19,24],n),rng.integers(40,81,n))
        else:
            key = rng.choice([40,45,50,55,59,64],n)
        key = np.where((key<LOW)|(key>=LOW+KEYS),rng.integers(LOW,LOW+KEYS,n),key)
        intended = voices>v
        bleed = (~intended)&((v==6)&(rnd()<.6) | (v==1)&(rnd()<.31))
        mask = intended|bleed
        if not mask.any(): continue
        delay = np.where((v==0)|(rnd()<.48),age,.008+rnd()*.25)
        # Ringing note from an earlier position cut off by the current pick.
        tail = (v==2)&(~intended)&(rnd()<.48)&(voices>0)
        dt = delay[:,None]-t
        env = np.minimum(1,np.maximum(0,dt/(.0002+.003*rnd(1))))
        env *= np.exp(np.minimum(t,delay[:,None])*(2+6*rnd(1)))
        env[tail] = np.clip((t-age[tail,None])/.004,0,1)
        strength = np.where(intended, 1. if v==0 else 10**(-.76*rnd()),10**(-.83-1.15*rnd()))
        strength[tail] = .12+rnd()[tail]
        f = hz(key+np.clip(rng.standard_normal(n)*.105,-.32,.32))[:,None]
        a = (2*np.pi*f*t).astype('f')
        b = .000001 + .00016*rnd(1)**3
        slope = .42+1.55*rnd(1)
        ph = 2*np.pi*rnd(1)
        pick = .05+.42*rnd(1)
        pickup = .04+.22*rnd(1)
        y = np.zeros_like(mix)
        for k in range(1,17):
            amp = np.sin(np.pi*k*pick)*np.sin(np.pi*k*pickup)*k**(-slope)*(.25+.95*rnd(1))
            amp *= np.clip((5200-k*f)/1600,0,1)
            if k==1: amp *= np.where(rnd(1)<.09,.12,1.)
            if k>1: amp *= (slope<1.85)
            y += amp*np.sin(a*(k*np.sqrt(1+b*k*k))+k*ph+1.6*rnd(1))
        y /= np.maximum(.0001, np.sqrt(np.mean(y*y,axis=1,keepdims=True)))
        y += np.exp(-np.abs(dt)*420)*rng.standard_normal(y.shape)*rnd(1)*1.8
        mix += y*env*((mask|tail)*strength)[:,None]
        target[rows[mask],key[mask]-LOW,0] = 1
        target[rows[intended],key[intended]-LOW,1] = 1
    noise = rng.standard_normal(mix.shape)
    mix += noise*(.001+.16*rnd(1)**4+2*rnd(1)**6*np.exp(-abs(t-.034*rnd(1))*500))
    return features(mix),target


def train(frames, epochs, path):
    start = time.time()
    torch.manual_seed(17)
    torch.set_num_threads(5)
    rng = np.random.default_rng(17)
    x,y = torch.empty(frames,KEYS,112), torch.empty(frames,KEYS,2)
    for i in range(0,frames,256):
        a,b=synth(rng,min(frames-i,256))
        x[i:i+len(a)],y[i:i+len(a)]=torch.from_numpy(a),torch.from_numpy(b)
    x,y=x.flatten(0,1),y.flatten(0,1)
    # The final feature is a bias. Export input-major weights so the Rust
    # evaluator can SIMD across output neurons, without an inference runtime.
    net=nn.Sequential(nn.Linear(112,64,bias=False),nn.ReLU(),nn.Linear(64,32),nn.ReLU(),nn.Linear(32,2))
    opt=torch.optim.AdamW(net.parameters(),lr=.004,weight_decay=.0003)
    train_n=int(frames*.94)*KEYS
    print('frames',frames,'synth seconds',round(time.time()-start,1),flush=True)
    for epoch in range(epochs):
        net.train()
        opt.param_groups[0]['lr']=.00035+.004*np.cos(np.pi*.5*epoch/epochs)**2
        for ix in torch.randperm(train_n).split(4096):
            z=net(x[ix]); truth=y[ix]
            loss=nn.functional.binary_cross_entropy_with_logits(z,truth)
            opt.zero_grad(set_to_none=True); loss.backward(); opt.step()
        with torch.no_grad():
            pred=net(x[train_n:]).sigmoid()[:,1]>.5
            pos=y[train_n:,1]>.5
            tp=(pos & pred).sum().item()
            print(epoch+1, 'sec %.1f'%(time.time()-start),'precision %.4f recall %.4f'%(tp/max(1,pred.sum()),tp/pos.sum()),flush=True)
    Path(path).parent.mkdir(parents=True,exist_ok=True)
    with open(path,'wb') as f:
        for w in net.parameters(): w.detach().numpy().T.astype('<f4').tofile(f)

if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('--frames',type=int,default=48000)
    p.add_argument('--epochs',type=int,default=18)
    p.add_argument('--out',default='model/intent.bin')
    args=p.parse_args()
    train(args.frames,args.epochs,args.out)
