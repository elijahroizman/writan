"""fetch_mail.py <out.jsonl>: first emails of the synthetic set, read out of its zips with range requests."""

import io, json, sys, struct, zlib, random, email, email.policy, urllib.request, collections, time
import concurrent.futures as cf, pyarrow.parquet as pq

R = "https://huggingface.co/datasets/sinabis-group/sinabis-10m-synthetic-emails/resolve/main/"
UA = {"User-Agent": "dataset-fetch/1.0"}
CAP = {"en": 5000, "es": 1500, "ja": 1200, "zh": 1200, "ar": 1200}  # per part; the rest whole
real = {}


def url(part, fresh=False):
    if fresh or part not in real:
        q = urllib.request.Request(R + part, headers={**UA, "Range": "bytes=0-0"})
        real[part] = urllib.request.urlopen(q, timeout=60).url
    return real[part]


def get(part, a, b):
    for i in range(6):
        try:
            q = urllib.request.Request(url(part, i > 0), headers={**UA, "Range": f"bytes={a}-{b}"})
            return urllib.request.urlopen(q, timeout=90).read()
        except Exception as e:
            err = e
            time.sleep(1.5 * (i + 1))
    raise err


def size(part):
    q = urllib.request.Request(url(part), headers={**UA, "Range": "bytes=0-0"})
    return int(urllib.request.urlopen(q, timeout=60).headers["Content-Range"].split("/")[1])


def index(part, want):
    n = size(part)
    t = get(part, n - 66000, n - 1)
    i = t.rfind(b"PK\x06\x06")
    if i >= 0:
        cs, co = struct.unpack("<QQ", t[i + 40 : i + 56])
    else:
        i = t.rfind(b"PK\x05\x06")
        cs, co = struct.unpack("<II", t[i + 12 : i + 20])
    d = b"".join(get(part, a, min(a + (32 << 20), co + cs) - 1) for a in range(co, co + cs, 32 << 20))
    out, p = {}, 0
    while p + 46 <= len(d) and d[p : p + 4] == b"PK\x01\x02":
        (m,) = struct.unpack("<H", d[p + 10 : p + 12])
        c, u = struct.unpack("<II", d[p + 20 : p + 28])
        a, b, k = struct.unpack("<HHH", d[p + 28 : p + 34])
        (o,) = struct.unpack("<I", d[p + 42 : p + 46])
        name = d[p + 46 : p + 46 + a].decode("utf8", "replace")
        if name in want:
            x, q = d[p + 46 + a : p + 46 + a + b], 0
            while q + 4 <= len(x):
                h, l = struct.unpack("<HH", x[q : q + 4])
                if h == 1 and o == 0xFFFFFFFF:
                    (o,) = struct.unpack("<Q", x[q + 4 + l - 8 : q + 4 + l])
                q += 4 + l
            out[name] = (o, c, m)
        p += 46 + a + b + k
    return out


def text(raw):
    m = email.message_from_bytes(raw, policy=email.policy.default)
    b = m.get_body(("plain",))
    return str(m["subject"] or ""), b.get_content() if b else ""


def one(part, row, at):
    o, c, m = at
    d = get(part, o, o + 30 + 400 + min(c, 60000))  # an attachment comes after the text
    a, b = struct.unpack("<HH", d[26:30])
    z = d[30 + a + b : 30 + a + b + c]
    raw = z if m == 0 else zlib.decompressobj(-15).decompress(z)
    s, t = text(raw)
    return {"title": s, "text": t, "lang": row["lang"], "type": row["topic"], "kind": row["kind"], "src": "mail"}


def main():
    random.seed(1)
    n = 0
    f = open(sys.argv[1], "w")
    for p in map(int, sys.argv[2:] or range(1, 9)):
        part = f"Sinabis_10M_emails_part_{p:02}.zip"
        pq_file = io.BytesIO(
            urllib.request.urlopen(
                urllib.request.Request(R + f"viewer/part_{p:02}.parquet", headers=UA), timeout=300
            ).read()
        )
        t = pq.read_table(pq_file, columns=["file", "lang", "kind", "pos", "topic"]).to_pylist()
        t = [r for r in t if str(r["pos"]) == "1" and r["kind"] in ("thread", "single", "lifecycle")]
        by = collections.defaultdict(list)
        for r in t:
            by[r["lang"]].append(r)
        pick = [r for l, v in by.items() for r in random.sample(v, min(len(v), CAP.get(l, 10**9)))]
        idx = index(part, {r["file"] for r in pick})
        print(part, len(pick), len(idx), flush=True)
        with cf.ThreadPoolExecutor(16) as ex:
            for g in cf.as_completed([ex.submit(one, part, r, idx[r["file"]]) for r in pick if r["file"] in idx]):
                try:
                    f.write(json.dumps(g.result(), ensure_ascii=False) + "\n")
                    n += 1
                except Exception as e:
                    print("miss", repr(e)[:100], flush=True) if n % 50 == 0 else None
        f.flush()
        print("have", n, flush=True)


main()
