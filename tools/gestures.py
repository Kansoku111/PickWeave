"""Offline training for a causal onset classifier, complementary to train.py.
The same pitch, nominal strength and timing ranges are used for both labels.
Only data synthesised here goes into this model. No GuitarSet samples.
"""
import argparse
from pathlib import Path

import numpy as np
from scipy.signal import butter, sosfilt
import torch
from torch import nn

FS = 12000
HOP = 60
STEPS = 9
LENGTH = HOP * STEPS + 3


def features(x):
    """Oldest first. Per-hop RMS and peak of signal and its differences."""
    values = []
    for order in range(4):
        if order:
            x = np.diff(x, axis=1)
        block = x[:, -STEPS*HOP:].reshape(-1, STEPS, HOP)
        rms = np.sqrt(np.mean(block**2, axis=2) + 1e-12)
        peak = np.abs(block).max(2)
        values.extend([rms, peak])
    f = np.log2(1e-5 + np.stack(values, axis=2))
    reference = f[:, :, :1].max(1, keepdims=True)
    return ((f - reference) * .125).reshape(len(x), -1).astype('f')


def batch(rng, n):
    def r():
        return rng.random((n, 1))

    def noise():
        return rng.standard_normal((n, LENGTH))

    def sine(key, tau):
        pitch = 2**((key - 69) / 12)
        phase = 2*np.pi*440 * pitch * tau + r()*np.pi*2
        x = np.zeros_like(tau)
        position = .09 + r()*.38
        fall = .55 + 1.25*r()
        cutoff = .8 + r()*.4
        for h in range(1, 15):
            amp = np.sin(h*position*np.pi) * h**(-fall) * (.35 + r())
            amp *= np.clip((5200*cutoff - h*440*pitch)/1500, 0, 1)
            x += amp * np.sin(h*phase + r()*2.2)
        return x / np.maximum(.01, np.sqrt((x*x).mean(1, keepdims=True)))

    # 1-42 ms after the putative change. Target: evidence of a new pick,
    # rather than simply the ending of a note or sympathy of another string.
    t = np.arange(1-LENGTH, 1)[None, :] / FS
    new = r() < .5
    fretted = rng.integers(40, 80, (n, 1))
    key = np.where(r() < .43, fretted, rng.integers(40, 80, (n, 1)))
    tau = t + (.001 + r()*.041)
    damp = r() < .72
    turn = .001 + r()*.009
    prev = sine(fretted, np.broadcast_to(t, (n, LENGTH)))
    end = np.where(damp, np.clip((.005 - r()*.007 - tau)/turn, 0, 1), 1.)
    prior = prev * end * (r() > .085)

    # Same string level draw in both classes, not RMS after adding transients.
    rel = 10**((-27 + r()*30) / 20)
    string = sine(key, tau)
    rise = np.where(new | (r() < .33), .0004 + .004*r(), .009 + .036*r())
    attack = np.maximum(tau, 0.)
    ring = string * np.clip(tau/rise, 0, 1) * np.exp(-attack*(1. + 5.*r()))
    ring *= np.where(r() < .15, np.exp(-attack*75), 1.)
    pick = noise() * (tau >= 0) * np.exp(-attack/(.0007 + .0028*r()))
    pick *= np.where(new, (.12 + .78*r()) * (r() > .055), .015*r())

    # Fret noise on release and a second held note are independent of the class.
    prior += noise() * np.exp(-abs(tau)*1800) * (r() < .15) * .04
    mixed = prior + (ring + pick)*rel
    background = sine(rng.integers(40, 71, (n, 1)), np.broadcast_to(t, (n, LENGTH)))
    mixed += background * (r() < .32) * r() * .9
    mixed += np.sin(2*np.pi*(50 + 10*(r() < .5))*t) * r() * .03
    mixed += noise() * (.00004 + .012*r()**4)
    # Mild high frequency variation due to pickups and antialias filtering.
    sos = butter(3, rng.uniform(4300, 5250), fs=FS, output='sos')
    padded = np.pad(mixed, ((0, 0), (48, 0)), mode='reflect')
    mixed = sosfilt(sos, padded)[:, 48:]
    return features(mixed * 10**(-2.0 + 1.5*r())), new.astype('f')


def learn(path, n):
    rng = np.random.default_rng(1227)
    torch.manual_seed(1227)
    torch.set_num_threads(4)
    batches = [batch(rng, min(n-i, 512)) for i in range(0, n, 512)]
    x, y = (torch.from_numpy(np.vstack(a)) for a in zip(*batches))
    net = nn.Sequential(nn.Linear(72, 48), nn.ReLU(), nn.Linear(48, 16),
                        nn.ReLU(), nn.Linear(16, 1))
    opt = torch.optim.AdamW(net.parameters(), lr=.005)
    stop = int(.92*n)
    for epoch in range(32):
        if epoch == 23:
            opt.param_groups[0]['lr'] = .001
        for ix in torch.randperm(stop).split(512):
            loss = nn.functional.binary_cross_entropy_with_logits(net(x[ix]), y[ix])
            opt.zero_grad(set_to_none=True)
            loss.backward()
            opt.step()
    with torch.no_grad():
        pred = net(x[stop:]).sigmoid() > .7
        pos = y[stop:] > .5
        correct = (pos & pred).sum()
        print('validation n', len(pred), 'P', float(correct / pred.sum()),
              'R', float(correct / pos.sum()))
    with Path(path).open('wb') as out:
        for w in net.parameters():
            w.detach().numpy().T.astype('<f4').tofile(out)


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--out', default='model/gesture.bin')
    parser.add_argument('--size', type=int, default=80000)
    args = parser.parse_args()
    learn(args.out, args.size)
