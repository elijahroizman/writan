"""export.py <checkpoint> <out.bin>: the network with 8-bit weights. export.py test <out.bin>: a tiny one, with expected scores."""

import struct
import sys

import numpy as np
import torch
from net import Grid


def pack(net):
    c = net.config
    o = [b"WTN1", struct.pack("4B", c["width"] // 8, c["heads"], c["layers"], 0)]
    f = lambda t: o.append(t.detach().float().numpy().astype("<f4").tobytes())

    def lin(m):
        w = m.weight.detach().float()
        s = (w.abs().amax(1) / 127).clamp_min(1e-12)
        q = (w / s[:, None]).round().clamp(-127, 127)
        f(s)
        f(m.bias)
        o.append(q.numpy().astype("i1").tobytes())
        m.weight.data = q * s[:, None]

    def norm(m):
        f(m.weight)
        f(m.bias)

    lin(net.inp)
    lin(net.inp2)
    lin(net.rel1)
    lin(net.rel2)
    for b in net.blocks:
        norm(b.n1)
        lin(b.qkv)
        lin(b.mix)
        norm(b.n2)
        lin(b.up)
        lin(b.down)
    norm(net.norm)
    lin(net.links)
    lin(net.labels)
    return b"".join(o)


def load(p):
    s = torch.load(p, map_location="cpu", weights_only=True)
    n = Grid(**s["config"])
    n.load_state_dict(s["model"])
    return n.eval()


if __name__ == "__main__":
    if sys.argv[1] != "test":
        open(sys.argv[2], "wb").write(pack(load(sys.argv[1])))
        sys.exit()
    torch.manual_seed(3)
    n = Grid(16, 2, 2).eval()
    b = pack(n)
    W, L = 14, 5
    r = np.random.default_rng(3)
    xy = np.stack([np.repeat(np.arange(4), 4)[:W] * 60 + 20, np.tile(np.arange(4), 4)[:W] * 14 + 30], 1) + r.random((W, 2))
    box = np.concatenate([xy, xy + [25, 9]], 1)
    ln = np.array([[15, 26, 250, 26.5], [15, 40, 250, 41], [80, 26, 80.5, 90], [15, 90, 120, 90.5], [120, 90, 250, 90.5]])
    box = np.concatenate([box, ln]).astype("f4")
    ch = np.zeros((W + L, 5), "f4")
    ch[:W] = r.random((W, 5))
    kind = np.array([0] * W + [1, 1, 2, 1, 1])
    with torch.inference_mode():
        a, e = n(torch.tensor(box)[None], torch.tensor(ch)[None], torch.tensor(kind)[None], torch.ones(1, W + L, dtype=torch.bool))
    out = (
        struct.pack("<4I", len(b), W, L, 0)
        + b
        + box.tobytes()
        + ch[:W].tobytes()
        + a[0, :W].numpy().astype("<f4").tobytes()
        + e[0, :, :W, :W].numpy().astype("<f4").tobytes()
    )
    open(sys.argv[2], "wb").write(out)
    print(len(out), float(a.abs().max()), float(e.abs().max()))
