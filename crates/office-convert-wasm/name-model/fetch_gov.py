"""fetch_gov.py <out.jsonl>: GOV.UK pages and HTML publications, through its public content API."""

import json, sys, time, random, threading, urllib.request, urllib.parse, concurrent.futures as cf

UA = {"User-Agent": "dataset-fetch/1.0"}
WANT = dict(
    correspondence=7400,
    speech=2500,
    news_story=2500,
    press_release=1500,
    guidance=3000,
    detailed_guide=1000,
    policy_paper=1500,
    case_study=1500,
    notice=2000,
    foi_release=2500,
    decision=1000,
    authored_article=500,
    independent_report=800,
    corporate_report=2000,
    transparency=1500,
    form=800,
    world_news_story=800,
    statutory_guidance=500,
    consultation_outcome=600,
    research=600,
    promotional=500,
    government_response=400,
    recruitment=280,
)
gate = threading.Lock()
last = [0.0]


def get(path):
    for i in range(5):
        with gate:
            w = last[0] + 0.125 - time.time()
            if w > 0:
                time.sleep(w)
            last[0] = time.time()
        try:
            return json.loads(
                urllib.request.urlopen(
                    urllib.request.Request("https://www.gov.uk" + path, headers=UA), timeout=40
                ).read()
            )
        except urllib.error.HTTPError as e:
            if e.code in (404, 410, 403):
                return None
            time.sleep(4 * (i + 1))
        except Exception:
            time.sleep(2 * (i + 1))


def links(kind, n, q=None):
    out = []
    for s in range(0, n, 500):
        p = {"count": min(500, n - s), "start": s, "fields": "title,link"}
        if kind:
            p["filter_content_store_document_type"] = kind
        if q:
            p["q"] = q
        else:
            p["order"] = "-public_timestamp"
        j = get("/api/search.json?" + urllib.parse.urlencode(p)) or {"results": []}
        out += [r["link"] for r in j["results"] if r["link"].startswith("/")]
    return out


def page(kind, link):
    j = get("/api/content" + link)
    out = []
    if not j:
        return out
    d = j.get("details", {})
    html = [
        a
        for a in d.get("attachments", [])
        if a.get("attachment_type") == "html" and str(a.get("url", "")).startswith("/")
    ]
    for a in html[:3]:
        k = get("/api/content" + a["url"])
        if k and isinstance(k["details"].get("body"), str):
            out.append(
                dict(
                    title=k["title"],
                    parent=j["title"],
                    text=k["details"]["body"],
                    lang=k.get("locale", "en"),
                    type=kind,
                    src="gov",
                    html=True,
                )
            )
    if (
        not html
        and isinstance(d.get("body"), str)
        and kind
        not in (
            "correspondence",
            "transparency",
            "corporate_report",
            "form",
            "notice",
            "decision",
            "foi_release",
            "policy_paper",
            "guidance",
            "independent_report",
        )
    ):
        out.append(
            dict(
                title=j["title"],
                parent=None,
                text=d["body"],
                lang=j.get("locale", "en"),
                type=kind,
                src="gov",
                html=True,
            )
        )
    return out


jobs = [(k, l) for k, n in WANT.items() for l in links(k, n)] + [
    ("minutes", l) for l in links(None, 1000, "minutes of meeting") + links(None, 1000, "board meeting minutes")
]
seen = set()
jobs = [x for x in jobs if not (x[1] in seen or seen.add(x[1]))]
random.Random(1).shuffle(jobs)
print(len(jobs), flush=True)
with open(sys.argv[1], "w") as f, cf.ThreadPoolExecutor(10) as ex:
    n = 0
    for i, g in enumerate(cf.as_completed([ex.submit(page, *j) for j in jobs])):
        try:
            r = g.result()
        except Exception as e:
            print("miss", repr(e)[:80], flush=True)
            continue
        for x in r:
            f.write(json.dumps(x, ensure_ascii=False) + "\n")
            n += 1
        if i % 1000 == 0:
            f.flush()
            print(i, n, flush=True)
