import argparse
import json
import math
import pickle
import random
import time
import zlib
from collections import Counter
from pathlib import Path

import numpy as np
import torch
from data import Pages, batch, finish, sample
from decode import decode
from net import Grid, objective

X = ("region", "rows", "cols", "grid", "exact", "cells")


def held(k):
    return zlib.crc32(k.split("_")[0].encode()) % 50 == 0


@torch.inference_mode()
def score(net, V, device="cuda"):
    """Whole tables with every word in the right cell, and no other word in them."""
    net.eval()
    c = Counter()
    r = random.Random(0)
    for a in range(0, len(V), 16):
        it = [finish(sample(V, i, r, True), r, False) for i in range(a, min(len(V), a + 16))]
        b = [t.to(device) for t in batch(it)]
        with torch.autocast("cuda", torch.bfloat16):
            o = net(*b[:4])
        L, E = o[0].float().cpu().numpy(), o[1].float().cpu().numpy()
        for j, (box, _, kind, _, g) in enumerate(it):
            n = int((kind == 0).sum())
            p = decode(box[:n], L[j, :n], E[j, :, :n, :n])[g]
            y = V[a + j][5].copy()
            for t in np.unique(y[y[:, 4] >= 0, 4]):
                m = y[:, 4] == t
                y[m, 0] = np.unique(y[m, 0], return_inverse=True)[1]
                c["rows"] += (p[m, 0] == y[m, 0]).all()
                c["cols"] += (p[m, 1] == y[m, 1]).all()
                q = np.unique(p[m, 4])
                c["tables"] += 1
                same = len(q) == 1 and q[0] >= 0 and ((p[:, 4] == q[0]) == m).all()
                c["region"] += same
                ok = (p[m, :2] == y[m, :2]).all(1)
                c["cells"] += int(ok.sum())
                c["words"] += int(m.sum())
                c["grid"] += same and ok.all()
                c["exact"] += same and (p[m, :4] == y[m, :4]).all()
    net.train()
    return {k: round(c[k] / c["tables" if k in X[:5] else "words"], 4) for k in X}


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--out", default="run")
    p.add_argument("--steps", type=int, default=60000)
    p.add_argument("--width", type=int, default=160)
    p.add_argument("--layers", type=int, default=5)
    p.add_argument("--heads", type=int, default=5)
    p.add_argument("--lr", type=float, default=6e-4)
    p.add_argument("--budget", type=float, default=4e6)
    p.add_argument("--init")
    p.add_argument("--hard", type=float, default=0.18)
    p.add_argument("--workers", type=int, default=16)
    a = p.parse_args()
    import data

    data.HARD = a.hard
    P = pickle.load(open("pages.pkl", "rb"))
    V = [x for x in P if held(x[0])][:500]
    P = [x for x in P if not held(x[0])]
    out = Path(a.out)
    out.mkdir(exist_ok=True)
    torch.manual_seed(1)
    torch.backends.cuda.matmul.allow_tf32 = True
    net = Grid(a.width, a.heads, a.layers).cuda()
    ema = None
    if a.init:
        net.load_state_dict(torch.load(a.init, map_location="cpu", weights_only=False)["model"])
    opt = torch.optim.AdamW(net.parameters(), lr=a.lr, weight_decay=0.02, betas=(0.9, 0.98), fused=True)
    dl = iter(
        torch.utils.data.DataLoader(Pages(P, 7, a.budget), batch_size=None, num_workers=a.workers, pin_memory=True, prefetch_factor=6)
    )
    log = open(out / "log.jsonl", "a")
    say = lambda **k: (print(json.dumps(k), flush=True), log.write(json.dumps(k) + "\n"), log.flush())
    say(train=len(P), val=len(V), parameters=sum(q.numel() for q in net.parameters()))
    t = time.time()
    tot = 0.0
    seen = 0
    best = -1
    avg = {k: v.detach().clone() for k, v in net.state_dict().items()}
    for i in range(1, a.steps + 1):
        b = [z.cuda(non_blocking=True) for z in next(dl)]
        seen += len(b[0])
        for g in opt.param_groups:
            g["lr"] = a.lr * min(1, i / 1000) * (0.03 + 0.97 * 0.5 * (1 + math.cos(math.pi * i / a.steps)))
        with torch.autocast("cuda", torch.bfloat16):
            o = net(*b[:4])
        l = objective(o, b[2], b[3], b[4])
        opt.zero_grad(set_to_none=True)
        l.backward()
        gn = torch.nn.utils.clip_grad_norm_(net.parameters(), 1.0)
        if torch.isfinite(gn):
            opt.step()
        with torch.no_grad():
            d = min(0.999, i / (i + 100))
            torch._foreach_lerp_(list(avg.values()), [v for v in net.state_dict().values()], 1 - d)
        if i % 50 == 0:
            tot += float(l)
        if i % 1000 == 0:
            say(
                step=i,
                loss=round(tot / 20, 4),
                pages=seen,
                seconds=round(time.time() - t),
                mib=round(torch.cuda.max_memory_allocated() / 2**20),
            )
            tot = 0.0
        if i % 5000 == 0 or i == a.steps:
            e = Grid(a.width, a.heads, a.layers).cuda()
            e.load_state_dict(avg)
            s = score(e, V)
            say(step=i, validation=s)
            torch.save(dict(model=avg, config=net.config, step=i, validation=s), out / "last.pt")
            if s["exact"] >= best:
                best = s["exact"]
                torch.save(dict(model=avg, config=net.config, step=i, validation=s), out / "best.pt")


if __name__ == "__main__":
    main()
