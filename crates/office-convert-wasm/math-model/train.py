import argparse, json, time, sys
from pathlib import Path
import numpy as np, torch, torch.nn.functional as F
from model import Reader, NS


class Data:
    def __init__(s, f):
        z = np.load(f)
        s.F, s.C, s.Y, s.n, s.m = [z[k] for k in ("F", "C", "Y", "n", "m")]
        s.len = len(s.n) - 1

    def get(s, i):
        a, b = s.n[i], s.n[i + 1]
        return s.F[a:b], s.C[a:b], s.Y[s.m[i] : s.m[i + 1]]


def shake(f, c, y, rng):
    f = f.copy()
    k = rng.uniform(0.6, 1.6)
    f *= k
    u = np.median(f[f[:, 6] > 0, 6]) if (f[:, 6] > 0).any() else 10
    f[:, :4] += rng.normal(0, 0.006 * u, (len(f), 4))
    f[:, 4:6] += rng.normal(0, 0.004 * u, (len(f), 2))
    if rng.random() < 0.3:
        f[:, [0, 2, 4]] *= rng.uniform(0.94, 1.08)
    c = c.copy()
    c[(rng.random(len(c)) < 0.02) & (c != 1)] = 0
    return f, c, y


def batch(items):
    n = max(len(i[0]) for i in items)
    m = max(len(i[2]) for i in items) - 1
    b = len(items)
    f = np.zeros((b, n, 7), np.float32)
    c = np.zeros((b, n), np.int64)
    v = np.zeros((b, n), bool)
    y = np.zeros((b, m), np.int64)
    t = np.full((b, m), -100, np.int64)
    for i, (a, d, e) in enumerate(items):
        k = len(a)
        f[i, :k] = a
        c[i, :k] = d
        v[i, :k] = True
        y[i, : len(e) - 1] = e[:-1]
        t[i, : len(e) - 1] = e[1:]
    return [torch.from_numpy(z) for z in (f, c, v, y, t)]


class Stream(torch.utils.data.IterableDataset):
    def __init__(s, data, seed, budget):
        s.d, s.seed, s.budget = data, seed, budget

    def __iter__(s):
        w = torch.utils.data.get_worker_info()
        rng = np.random.default_rng((s.seed, w.id if w else 0))
        L = np.diff(s.d.n) + np.diff(s.d.m)
        while True:
            pick = rng.integers(0, s.d.len, 6000)
            pick = pick[np.argsort(L[pick] + rng.normal(0, 3, len(pick)))]
            out = []
            cur = []
            big = 0
            for i in pick:
                big = max(big, L[i])
                if cur and big * (len(cur) + 1) > s.budget:
                    out.append(cur)
                    cur = []
                    big = L[i]
                cur.append(i)
            out.append(cur)
            for k in rng.permutation(len(out)):
                yield batch([shake(*s.d.get(i), rng) for i in out[k]])


@torch.inference_mode()
def score(net, V, limit=2000):
    net.eval()
    ok = tot = 0
    step = [0, 0]
    order = np.argsort(np.diff(V.n))[:: max(1, V.len // limit)]
    for a in range(0, len(order), 64):
        f, c, v, y, t = [z.cuda() for z in batch([V.get(i) for i in order[a : a + 64]])]
        with torch.autocast("cuda", torch.bfloat16):
            o = net(f, c, v, y)
        hit = (o.argmax(-1) == t) | (t == -100)
        ok += hit.all(1).sum().item()
        tot += len(t)
        step[0] += (hit & (t != -100)).sum().item()
        step[1] += (t != -100).sum().item()
    net.train()
    return ok / tot, step[0] / step[1]


if __name__ == "__main__":
    a = argparse.ArgumentParser()
    a.add_argument("--data", default="work/m1")
    a.add_argument("--out", required=True)
    a.add_argument("--steps", type=int, default=60000)
    a.add_argument("--lr", type=float, default=1e-3)
    a.add_argument("--budget", type=int, default=16000)
    a.add_argument("--workers", type=int, default=12)
    a.add_argument("--init")
    a.add_argument("--width", type=int, default=160)
    a.add_argument("--enc", type=int, default=4)
    a.add_argument("--dec", type=int, default=3)
    a.add_argument("--val", default="va")
    a = a.parse_args()
    vocab = len(json.load(open(a.data + ".json"))["vocab"]) + 2
    T, V = Data(a.data + "-train.npz"), Data(f"{a.data}-{a.val}.npz")
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    torch.manual_seed(1)
    torch.backends.cuda.matmul.allow_tf32 = True
    net = Reader(vocab, a.width, a.width // 32, a.enc, a.dec).cuda()
    if a.init:
        net.load_state_dict(torch.load(a.init, map_location="cpu")["model"])
    print(json.dumps(dict(train=T.len, val=V.len, parameters=sum(p.numel() for p in net.parameters()))), flush=True)
    opt = torch.optim.AdamW(net.parameters(), lr=a.lr, weight_decay=0.02, betas=(0.9, 0.98), fused=True)
    ema = None
    t0 = time.time()
    run = 0.0
    dl = iter(
        torch.utils.data.DataLoader(
            Stream(T, int(time.time()), a.budget),
            batch_size=None,
            num_workers=a.workers,
            pin_memory=True,
            prefetch_factor=8,
        )
    )
    for i in range(1, a.steps + 1):
        for g in opt.param_groups:
            g["lr"] = a.lr * min(1, i / 1000) * (0.03 + 0.97 * 0.5 * (1 + np.cos(np.pi * i / a.steps)))
        f, c, v, y, t = [z.cuda(non_blocking=True) for z in next(dl)]
        with torch.autocast("cuda", torch.bfloat16):
            o = net(f, c, v, y)
        l = F.cross_entropy(o.flatten(0, 1), t.flatten(), ignore_index=-100)
        opt.zero_grad(set_to_none=True)
        l.backward()
        torch.nn.utils.clip_grad_norm_(net.parameters(), 1.0)
        opt.step()
        if i % 50 == 0:
            run += l.item()
        if i >= a.steps // 4 and i % 20 == 0:
            s = net.state_dict()
            ema = (
                {k: v.detach().clone() for k, v in s.items()}
                if ema is None
                else {k: (ema[k].lerp(v, 0.02) if v.is_floating_point() else v) for k, v in s.items()}
            )
        if i % 2000 == 0 or i == a.steps:
            keep = None
            if ema:
                keep = {k: v.clone() for k, v in net.state_dict().items()}
                net.load_state_dict(ema)
            w, s = score(net, V)
            print(
                json.dumps(
                    dict(
                        step=i,
                        loss=round(run / 40, 4),
                        formulas=round(w, 4),
                        steps=round(s, 5),
                        seconds=int(time.time() - t0),
                        mib=torch.cuda.max_memory_allocated() >> 20,
                    )
                ),
                flush=True,
            )
            run = 0.0
            torch.save(dict(model=net.state_dict(), config=net.config), out / "last.pt")
            if keep:
                net.load_state_dict(keep)
