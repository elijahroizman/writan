"""train.py <data> --out <run>: learns from prep.py's documents."""

import argparse, random, time, os, torch, numpy as np
from net import Namer
from text import LONGEST

A = argparse.ArgumentParser()
A.add_argument("data")
A.add_argument("--out")
A.add_argument("--steps", type=int, default=12000)
A.add_argument("--width", type=int, default=160)
A.add_argument("--batch", type=int, default=192)
A.add_argument("--lr", type=float, default=2e-3)
A.add_argument("--embed", type=int, default=64)
A.add_argument("--hide", type=float, default=0.15)
A.add_argument("--drop", type=float, default=0.15)
A.add_argument("--good", type=float, default=0.6)
a = A.parse_args()
torch.set_num_threads(2)
SHARE = {"mail": 0.34, "gov": 0.27, "news": 0.2, "paper": 0.05, "school": 0.14}


class Docs:
    """All documents one after another on the GPU, and each one's phrases."""

    def __init__(s, path):
        z = np.load(path)
        s.at = np.concatenate([[0], np.cumsum(z["n"])])
        s.h = torch.from_numpy(z["h"].astype("i2")).cuda()
        s.x = torch.from_numpy(z["x"]).cuda()
        s.l = torch.from_numpy(z["l"].astype("i2")).cuda()
        s.best, s.src, s.lang, sp = z["best"], z["src"], z["lang"], z["s"]
        s.sp = sp[np.argsort(sp[:, 0], kind="stable")]
        s.to = np.searchsorted(s.sp[:, 0], np.arange(len(s.best) + 1))

    def __len__(s):
        return len(s.best)

    def size(s, i):
        return int(s.at[i + 1] - s.at[i])

    def phrases(s, i):
        return s.sp[s.to[i] : s.to[i + 1], 1:].tolist()


def batch(docs, ids):
    at, H, X, L = docs.at, docs.h, docs.x, docs.l
    ids = sorted(ids, key=docs.size)
    n = max(docs.size(i) for i in ids)
    off = torch.tensor([int(at[i]) for i in ids]).cuda()[:, None] + torch.arange(n).cuda()[None]
    size = torch.tensor([docs.size(i) for i in ids]).cuda()
    ok = torch.arange(n).cuda()[None] < size[:, None]
    off = off.clamp_max(len(H) - 1)
    y = np.zeros((len(ids), n * LONGEST + 1), "f4")
    for r, i in enumerate(ids):
        s, best = docs.phrases(i), docs.best[i]
        if best < a.good or not s:
            y[r, -1] = 1
            if best >= 0.45:
                y[r] = 0  # neither
            continue
        for q, b, e in s:
            b, e = int(b), int(e)
            y[r, b * LONGEST + e - b] = max(y[r, b * LONGEST + e - b], np.exp((q - best) * 30))
        # Said twice, the first is as good.
        y[r] /= y[r].sum()
    return (H[off].long(), X[off].float() / 120, L[off].masked_fill(~ok, -1), ok), torch.from_numpy(y).cuda(), ids


if __name__ == "__main__":
    train, val = Docs(a.data + ".train.npz"), Docs(a.data + ".val.npz")
    by = {s: np.flatnonzero(train.src == i).tolist() for i, s in enumerate(SHARE)}
    lang = {}
    for s, v in by.items():
        ls = train.lang[v]
        for l in set(ls.tolist()):
            lang.setdefault(s, []).append((np.array(v)[ls == l], float((ls == l).sum()) ** 0.5))
    print({s: len(v) for s, v in by.items()}, len(val), flush=True)
    net = Namer(width=a.width, embed=a.embed, drop=a.drop, hide=a.hide).cuda()
    ema = {k: v.clone() for k, v in net.state_dict().items()}
    print(sum(p.numel() for p in net.parameters()), "weights", flush=True)
    opt = torch.optim.AdamW(net.parameters(), lr=a.lr, weight_decay=0.05, betas=(0.9, 0.98))
    sch = torch.optim.lr_scheduler.OneCycleLR(opt, a.lr, total_steps=a.steps + 1, pct_start=0.05)
    os.makedirs(a.out, exist_ok=True)
    t0 = time.time()
    tot = best = 0
    src = list(SHARE)
    w = [SHARE[s] if by[s] else 0 for s in src]

    def check():
        keep = {k: v.clone() for k, v in net.state_dict().items()}
        net.load_state_dict(ema)
        net.eval()
        rows = []
        with torch.no_grad(), torch.autocast("cuda", torch.bfloat16):
            for k in range(0, len(val), 256):
                x, y, ids = batch(val, range(k, min(k + 256, len(val))))
                p = net(*x).float().softmax(1)
                v, j = p[:, :-1].max(1)
                for i, v, j in zip(ids, v.tolist(), j.tolist()):
                    q = {(b, e): q for q, b, e in val.phrases(i)}.get((j // LONGEST, j // LONGEST + j % LONGEST), 0)
                    rows.append((v, q, float(val.best[i]), src[val.src[i]]))
        net.load_state_dict(keep)
        net.train()
        rows.sort(reverse=True)
        said = [r for r in rows if r[0] > 0.3]
        check.ap = float(
            np.mean(
                [
                    np.mean(
                        [r[1] >= 0.5 for r in [x for x in rows if x[3] == s][: int(sum(x[3] == s for x in rows) * c)]]
                    )
                    for s in SHARE
                    for c in (0.25, 0.5)
                ]
            )
        )
        o = [
            f"all {check.ap:.3f} AP {np.mean([np.mean([r[1] >= 0.5 for r in rows[: int(len(rows) * c)]]) for c in (0.2, 0.4, 0.6)]):.3f}",
            f"said {len(said) / len(rows):.2f} right {np.mean([r[1] >= 0.5 for r in said]):.3f}",
        ]
        for s in SHARE:
            g = [r for r in rows if r[3] == s]
            c = [r for r in g if r[2] >= a.good]
            if c:
                o.append(f"{s} could {len(c) / len(g):.2f} did {np.mean([r[1] >= 0.5 for r in c]):.3f}")
        return " | ".join(o)

    for step in range(a.steps + 1):
        ids = []
        for s in random.choices(src, w, k=a.batch):
            g = lang[s]
            ids.append(int(random.choice(random.choices(g, [c for _, c in g])[0][0])))
        x, y, _ = batch(train, ids)
        with torch.autocast("cuda", torch.bfloat16):
            p = net(*x)
        use = y.sum(1) > 0
        loss = -(y * p.float().log_softmax(1)).sum(1)[use].mean()
        opt.zero_grad()
        loss.backward()
        torch.nn.utils.clip_grad_norm_(net.parameters(), 1.0)
        opt.step()
        sch.step()
        with torch.no_grad():
            k = min(0.999, step / (step + 200))
            for n, v in net.state_dict().items():
                ema[n].lerp_(v, 1 - k) if v.is_floating_point() else None
        tot += loss.item()
        if step % 1000 == 0 and step or step == 200:
            print(step, f"{tot / 1000:.3f}", f"{time.time() - t0:.0f}s", check(), flush=True)
            tot = 0
            torch.save({"config": net.config, "model": ema}, a.out + "/last.pt")
            if (ap := check.ap) > best:
                best = ap
                torch.save({"config": net.config, "model": ema}, a.out + "/best.pt")
