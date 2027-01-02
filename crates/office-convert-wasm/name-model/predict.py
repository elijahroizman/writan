"""predict.py <run> <tests.json> <out.json> [least]: the names the app would give, those from 60 and from 250 words, and what the model was surest of."""

import json, sys, torch
from net import Namer
from text import choose, name, read


def load(run):
    c = torch.load(run if run.endswith(".pt") else run + "/last.pt", map_location="cpu")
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
    run, tests, out = sys.argv[1:4]
    net = load(run)
    least = float(sys.argv[4]) if len(sys.argv) > 4 else 0
    with torch.no_grad():
        early, sure = (
            {d["id"]: say(net, d["text"]) for d in json.load(open(p))} for p in (tests[:-5] + "-60.json", tests)
        )
    enough = lambda said: {i: n if v >= least else None for i, (n, v) in said.items()}
    first, second = enough(early), enough(sure)
    # As in the app: the name from 60 words stays when there's none at 250.
    last = {i: second[i] or first[i] for i in second}
    for end, names in (
        (".json", last),
        ("-60.json", first),
        ("-250.json", second),
        (".sure", sure),
        ("-60.sure", early),
    ):
        json.dump(names, open(out[:-5] + end, "w"), ensure_ascii=False, indent=1)
