"""export.py <run> <out.bin>: the network with 8-bit weights, as `name.rs` reads it."""

import struct, sys, torch
from net import Namer, REACH


def pack(net):
    c = net.config
    o = [b"WNM1", struct.pack("<4B", c["width"] // 8, c["heads"], c["embed"] // 8, len(REACH))]
    floats = lambda t: o.append(t.detach().float().contiguous().numpy().astype("<f4").tobytes())

    def small(w):
        """Each row's weights as bytes, times a scale of its own. The network here gets the same."""
        s = (w.abs().amax(1) / 127).clamp_min(1e-12)
        q = (w / s[:, None]).round().clamp(-127, 127)
        return s, q.numpy().astype("i1").tobytes(), q * s[:, None]

    def rows(p, shape=None):
        w = p.data.float()
        s, b, near = small(w.reshape(len(w), -1))
        floats(s)
        o.append(b)
        p.data = near.reshape(w.shape)

    def linear(m):
        s, b, near = small(m.weight.data.float())
        floats(s)
        floats(m.bias)
        o.append(b)
        m.weight.data = near

    def norm(m):
        floats(m.weight)
        floats(m.bias)

    rows(net.emb.weight)
    linear(net.inp)
    for b in net.blocks:
        o.append(struct.pack("<2B", b.apart, bool(b.heads)))
        norm(b.n1)
        floats(b.near.bias)
        rows(b.near.weight)
        linear(b.up)
        linear(b.down)
        if b.heads:
            norm(b.n2)
            linear(b.qkv)
            linear(b.mix)
    norm(net.norm)
    linear(net.ends)
    floats(net.size)
    linear(net.none)
    return b"".join(o)


if __name__ == "__main__":
    c = torch.load(sys.argv[1] + "/best.pt", map_location="cpu")
    net = Namer(**c["config"]).eval()
    net.load_state_dict(c["model"])
    out = pack(net)
    open(sys.argv[2], "wb").write(out)
    torch.save({"config": net.config, "model": net.state_dict()}, sys.argv[1] + "/small.pt")
    print(len(out), "bytes")
