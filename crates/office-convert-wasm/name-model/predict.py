"""predict.py <run> <tests.json> <out.json> [least]: the model's names, and what it was surest of."""

import json, sys, torch
from net import Namer
from text import choose, name, read


def load(run):
    c = torch.load(run if run.endswith(".pt") else run + "/best.pt", map_location="cpu")
    n = Namer(**c["config"]).eval()
    n.load_state_dict(c["model"])
    return n


def say(net, text):
    t = read(text)
    if not t:
        return None, 0.0
    p = net(
        torch.tensor([[x[4] for x in t]]),
        (torch.tensor([[x[5] for x in t]]) * 120).round() / 120,
        torch.tensor([[x[3] for x in t]]),
        torch.ones(1, len(t), dtype=torch.bool),
    )[0].softmax(0)
    v, at = choose(t, p[:-1])
    return (name(t, *at), v) if at else (None, 0.0)


if __name__ == "__main__":
    torch.set_num_threads(2)
    net = load(sys.argv[1])
    least = float(sys.argv[4]) if len(sys.argv) > 4 else 0
    with torch.no_grad():
        o = {d["id"]: say(net, d["text"]) for d in json.load(open(sys.argv[2]))}
    json.dump(
        {k: n if v >= least else None for k, (n, v) in o.items()}, open(sys.argv[3], "w"), ensure_ascii=False, indent=1
    )
    json.dump(o, open(sys.argv[3][:-5] + ".sure", "w"), ensure_ascii=False, indent=1)
