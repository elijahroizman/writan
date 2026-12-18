"""Turn the baseline's raw JSON into a Markdown report and an HTML chart.

Usage: python3 bench/baseline/report.py RESULTS_DIR OUT.md OUT.html

RESULTS_DIR holds raw.json from driver.py, and optionally sizes.json from
sizes.py and meta.json from run.sh. Every number in the report is the median
of the runs, with the lowest and highest run beside it.
"""
import html
import json
import statistics
import sys
from pathlib import Path

# (key, label, unit, lower is better)
METRICS = [
    ("firstPaint", "Launch to first paint", "ms", True),
    ("ready", "Open: launch to 99% visually complete", "ms", True),
    ("visuallyComplete", "Launch to fully visually complete (within 0.2%)", "ms", True),
    ("typeMedian", "Typing, key to screen (median key)", "ms", True),
    ("typeP95", "Typing, key to screen (95th percentile key)", "ms", True),
    ("scrollFirst", "Scroll, first wheel click to first moved frame", "ms", True),
    ("scrollPerEvent", "Scroll, each wheel click to next moved frame", "ms", True),
    ("scrollMaxGap", "Scroll, longest gap between frames while scrolling", "ms", True),
    ("scrollFPS", "Scroll, changed frames per second", "fps", False),
    ("jump", "Ctrl+End, key to 99% visually complete", "ms", True),
    ("switch", "Next slide, key to 99% visually complete", "ms", True),
    ("save", "Save, Ctrl+S to file written", "ms", True),
    ("export", "Export to PDF (not like for like, see notes)", "ms", True),
    ("openPeakRSSMiB", "Peak RSS while opening", "MiB", True),
    ("peakRSSMiB", "Peak RSS, whole workflow", "MiB", True),
    ("settledRSSMiB", "Settled RSS after opening", "MiB", True),
    ("peakPSSMiB", "Peak PSS, whole workflow", "MiB", True),
    ("settledPSSMiB", "Settled PSS after opening", "MiB", True),
    ("xserverGrowthMiB", "X server growth after opening", "MiB", True),
    ("idleCPUPercent", "Idle CPU after opening (% of one core)", "%", True),
]
CASE_LABELS = {
    "startup": "Start with no file (Home)",
    "word-normal": "Word, normal .docx (7 pages)",
    "word-large": "Word, 300-page .docx",
    "sheet": "Sheet, normal .xlsx",
    "deck-normal": "Slides, normal deck (12 slides)",
    "deck-large": "Slides, 120-slide deck",
    "pdf-text": "PDF, 300 pages of text",
    "pdf-scan": "PDF, 40 scanned pages",
    "markdown": "Markdown, normal-notes.md",
    "photo": "Image, 12 MP JPEG",
}
MEMORY = ["peakRSSMiB", "settledRSSMiB"]
# Two-sided noise floor for "no slower": one 60 Hz frame, or 5%.
def no_slower(g, m):
    return g <= m + max(16.7, 0.05 * m)


def summarize(rows):
    out = {}
    for r in rows:
        if "error" in r:
            continue
        for key, *_ in METRICS:
            v = r.get(key)
            if isinstance(v, (int, float)):
                out.setdefault(r["case"], {}).setdefault(key, {}).setdefault(r["app"], []).append(v)
        if r.get("typeKeys"):
            out.setdefault(r["case"], {}).setdefault("_keys", {}).setdefault(r["app"], []).extend(r["typeKeys"])
    stats = {}
    for case, metrics in out.items():
        for key, apps in metrics.items():
            for app, vals in apps.items():
                stats.setdefault(case, {}).setdefault(key, {})[app] = dict(
                    median=statistics.median(vals), lo=min(vals), hi=max(vals), n=len(vals), values=vals)
    return stats


def pct(a, b):
    return (a - b) / b * 100 if b else float("nan")


def fmt(v, unit):
    if v is None:
        return "n/a"
    if unit in ("MiB", "%", "fps"):
        return f"{v:.1f}"
    return f"{v:.0f}" if v >= 100 else f"{v:.1f}"


def criteria(stats, sizes):
    res = []

    def collect(keys, test, label, cases=None):
        detail, ok, seen = [], True, False
        for case in CASE_LABELS:
            if cases and case not in cases:
                continue
            for key in keys:
                s = stats.get(case, {}).get(key, {})
                if "main" in s and "gpui" in s:
                    m, g = s["main"]["median"], s["gpui"]["median"]
                    passed = test(g, m)
                    seen = True
                    ok &= passed
                    if not passed:
                        detail.append(f"{case} {key}: GPUI {fmt(g, '')} vs main {fmt(m, '')}")
        res.append(dict(label=label, passed=ok if seen else None, failures=detail))

    collect(MEMORY, lambda g, m: g <= 0.5 * m, "Memory at least 50% lower (peak and settled RSS of the process tree, every workflow)")
    collect(["ready"], lambda g, m: g <= 0.7 * m, "Open at least 30% faster (launch with the file to 99% visually complete, every file)",
            cases=[c for c in CASE_LABELS if c != "startup"])
    collect(["typeMedian", "typeP95"], no_slower, "Typing no slower (median and 95th percentile key to screen, within one frame or 5%)")
    collect(["scrollFirst", "scrollPerEvent", "scrollMaxGap"], no_slower, "Scrolling no slower (first frame, per click and longest gap, within one frame or 5%)")
    if sizes:
        detail, ok, seen = [], True, False
        for t, v in sorted(sizes.get("targets", {}).items()):
            m, g = v.get("mainBinary"), v.get("gpuiBinary")
            if m and g:
                seen = True
                if g > 1.10 * m:
                    ok = False
                    detail.append(f"{t}: GPUI {g / 1e6:.1f} MB vs main {m / 1e6:.1f} MB ({pct(g, m):+.0f}%)")
        res.append(dict(label="Binary at most 10% larger than main's (every target where both binaries are known)",
                        passed=ok if seen else None, failures=detail))
    else:
        res.append(dict(label="Binary at most 10% larger than main's", passed=None, failures=["no sizes.json"]))
    return res


def markdown(rows, stats, sizes, meta):
    L = []
    crit = criteria(stats, sizes)
    L.append("# GPUI rewrite against main: desktop baseline\n")
    if meta:
        L.append(f"main `{meta.get('main', '?')}` (Tauri + React) against GPUI `{meta.get('gpui', '?')}` "
                 f"on {meta.get('host', '?')}, {meta.get('runs', '?')} runs per workflow, ABAB order. "
                 f"Measured {meta.get('date', '')}.\n")
    L.append("## Proposed merge criteria\n")
    L.append("Merge only when GPUI is clearly faster and lighter than main:\n")
    L.append("- Memory at least 50% lower.\n- Open at least 30% faster.\n- Typing and scrolling no slower.\n"
             "- Binary at most 10% larger than main's.\n")
    L.append("## Result against each criterion\n")
    L.append("| Criterion | Result | Where it fails |\n| --- | --- | --- |")
    for c in crit:
        r = {True: "Pass", False: "Fail", None: "Not measured"}[c["passed"]]
        L.append(f"| {c['label']} | {r} | {'; '.join(c['failures']) or 'None'} |")
    L.append("")
    L.append("## Results by workflow\n")
    L.append("Median of the runs, then the lowest and highest run. Change is GPUI against main; "
             "for frames per second higher is better, for everything else lower is better.\n")
    for case, label in CASE_LABELS.items():
        if case not in stats:
            continue
        L.append(f"### {label}\n")
        L.append("| Metric | main | GPUI | Change |\n| --- | ---: | ---: | ---: |")
        for key, mlabel, unit, _ in METRICS:
            s = stats[case].get(key)
            if not s:
                continue
            def cell(app):
                if app not in s:
                    return "n/a"
                x = s[app]
                return f"{fmt(x['median'], unit)} {unit} ({fmt(x['lo'], unit)} to {fmt(x['hi'], unit)})"
            change = f"{pct(s['gpui']['median'], s['main']['median']):+.0f}%" if "main" in s and "gpui" in s and s["main"]["median"] else ""
            L.append(f"| {mlabel} | {cell('main')} | {cell('gpui')} | {change} |")
        keys = stats[case].get("_keys")
        if keys and "main" in keys and "gpui" in keys:
            def pool(app):
                v = sorted(keys[app]["values"])
                return f"{statistics.median(v):.1f} ms median, {v[int(0.95 * (len(v) - 1))]:.1f} ms p95, {v[-1]:.1f} ms worst over {len(v)} keys"
            L.append(f"\nAll keys pooled: main {pool('main')}; GPUI {pool('gpui')}.")
        modes = {r["app"]: r.get("exportMode") for r in rows if r["case"] == case and r.get("exportMode")}
        if modes:
            L.append(f"\nExport finishes differently: main {modes.get('main', 'n/a')}, GPUI {modes.get('gpui', 'n/a')}.")
        L.append("")
    if sizes:
        L.append("## Binary and installer sizes\n")
        L.append(sizes.get("note", "") + "\n")
        L.append("| Target | main binary | GPUI binary | Change | main installers | GPUI installers |\n| --- | ---: | ---: | ---: | --- | --- |")
        for t, v in sorted(sizes.get("targets", {}).items()):
            mb, gb = v.get("mainBinary"), v.get("gpuiBinary")
            ch = f"{pct(gb, mb):+.0f}%" if mb and gb else ""
            mi = ", ".join(f"{k} {b / 1e6:.1f} MB" for k, b in sorted(v.get("mainInstallers", {}).items())) or "n/a"
            gi = ", ".join(f"{k} {b / 1e6:.1f} MB" for k, b in sorted(v.get("gpuiInstallers", {}).items())) or "n/a"
            L.append(f"| {t} | {f'{mb / 1e6:.1f} MB' if mb else 'n/a'} | {f'{gb / 1e6:.1f} MB' if gb else 'n/a'} | {ch} | {mi} | {gi} |")
        L.append("")
    errors = [r for r in rows if "error" in r]
    if errors:
        L.append("## Failed runs\n")
        for r in errors:
            L.append(f"- {r['case']} {r['app']} run {r['run']}: {r['error']}")
        L.append("")
    return "\n".join(L)


CSS = """
:root{--surface:#ffffff;--text:#191919;--muted:#666666;--grid:#e6e6e6;--gpui:#257de0;--main:#f47230;--pass:#008a17;--fail:#ec4647;color-scheme:light}
@media (prefers-color-scheme:dark){:root:not([data-theme="light"]){--surface:#191919;--text:#efefef;--muted:#9c9c9c;--grid:#333333;--gpui:#338ced;--main:#e76624;--pass:#0aac23;--fail:#eb6263;color-scheme:dark}}
:root[data-theme="dark"]{--surface:#191919;--text:#efefef;--muted:#9c9c9c;--grid:#333333;--gpui:#338ced;--main:#e76624;--pass:#0aac23;--fail:#eb6263;color-scheme:dark}
*{box-sizing:border-box}body{margin:0;background:var(--surface);color:var(--text);font:14px/1.45 system-ui,-apple-system,"Segoe UI",sans-serif}
main{max-width:1100px;margin:0 auto;padding:24px 16px 64px}h1{font-size:22px;margin:0 0 4px}h2{font-size:17px;margin:32px 0 8px}
p.meta{color:var(--muted);margin:0 0 16px}.legend{display:flex;gap:16px;align-items:center;margin:8px 0 16px;color:var(--muted)}
.sw{display:inline-block;width:12px;height:12px;border-radius:3px;margin-right:6px;vertical-align:-1px}
.crit{width:100%;border-collapse:collapse}.crit td,.crit th{border-bottom:1px solid var(--grid);padding:6px 8px;text-align:left;vertical-align:top}
.badge{font-weight:600}.badge.pass{color:var(--pass)}.badge.fail{color:var(--fail)}.badge.na{color:var(--muted)}
.controls{display:flex;flex-wrap:wrap;gap:8px;margin:8px 0}.controls button{border:1px solid var(--grid);background:transparent;color:var(--text);border-radius:6px;padding:4px 10px;cursor:pointer;font:inherit}
.controls button[aria-pressed=true]{background:var(--text);color:var(--surface)}
.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(320px,1fr));gap:16px}
.card{border:1px solid var(--grid);border-radius:8px;padding:12px}.card h3{font-size:13px;margin:0 0 2px}.card .sub{color:var(--muted);font-size:12px;margin-bottom:6px}
svg text{fill:var(--text);font-size:11px}svg .muted{fill:var(--muted)}svg .gl{stroke:var(--grid)}
.tip{position:fixed;pointer-events:none;background:var(--text);color:var(--surface);padding:6px 8px;border-radius:6px;font-size:12px;display:none;max-width:280px}
details{margin-top:24px}table.data{border-collapse:collapse;font-size:12px;width:100%}table.data td,table.data th{border-bottom:1px solid var(--grid);padding:3px 6px;text-align:right}table.data td:first-child,table.data th:first-child,table.data td:nth-child(2),table.data th:nth-child(2){text-align:left}
.wrap{overflow-x:auto}
"""

JS = """
const D = JSON.parse(document.getElementById('data').textContent);
const tip = document.getElementById('tip');
let current = 'word-normal';
function fmt(v,u){ if(v==null) return 'n/a'; return (u==='MiB'||u==='%'||u==='fps')? v.toFixed(1) : (v>=100? v.toFixed(0): v.toFixed(1)); }
function render(){
  document.querySelectorAll('.controls button').forEach(b=>b.setAttribute('aria-pressed', b.dataset.case===current));
  const grid = document.getElementById('charts'); grid.innerHTML='';
  const s = D.stats[current] || {};
  for (const [key,label,unit,lower] of D.metrics){
    const m = s[key]; if(!m) continue;
    const apps = ['main','gpui'].filter(a=>m[a]);
    const max = Math.max(...apps.map(a=>m[a].hi)) * 1.08 || 1;
    const W=300, rowH=30, H=apps.length*rowH+22, x0=44;
    const sc = v => x0 + (W-x0-8) * v / max;
    let svg = `<svg viewBox="0 0 ${W} ${H}" width="100%" role="img" aria-label="${label}">`;
    for (let i=0;i<=4;i++){ const v=max*i/4, x=sc(v); svg+=`<line class="gl" x1="${x}" x2="${x}" y1="0" y2="${H-18}"/><text class="muted" x="${x}" y="${H-4}" text-anchor="middle">${fmt(v,unit)}</text>`; }
    apps.forEach((a,i)=>{
      const y=i*rowH+4, v=m[a], c = a==='gpui'?'var(--gpui)':'var(--main)';
      const w = Math.max(2, sc(v.median)-x0);
      svg+=`<text x="${x0-6}" y="${y+14}" text-anchor="end">${a==='gpui'?'GPUI':'main'}</text>`;
      svg+=`<path d="M${x0},${y+4} h${w-4} a4,4 0 0 1 4,4 v8 a4,4 0 0 1 -4,4 h-${w-4} z" fill="${c}"/>`;
      svg+=`<line x1="${sc(v.lo)}" x2="${sc(v.hi)}" y1="${y+12}" y2="${y+12}" stroke="var(--text)" stroke-width="1.5"/>`;
      svg+=`<line x1="${sc(v.lo)}" x2="${sc(v.lo)}" y1="${y+8}" y2="${y+16}" stroke="var(--text)" stroke-width="1.5"/><line x1="${sc(v.hi)}" x2="${sc(v.hi)}" y1="${y+8}" y2="${y+16}" stroke="var(--text)" stroke-width="1.5"/>`;
      svg+=`<rect x="0" y="${y}" width="${W}" height="${rowH}" fill="transparent" data-tip="${a==='gpui'?'GPUI':'main'}: median ${fmt(v.median,unit)} ${unit}, runs ${fmt(v.lo,unit)} to ${fmt(v.hi,unit)} (n=${v.n})"/>`;
    });
    svg+='</svg>';
    let change='';
    if (m.main && m.gpui && m.main.median){ const p=(m.gpui.median-m.main.median)/m.main.median*100; const better = lower? p<0 : p>0; change = `GPUI ${p>=0?'+':''}${p.toFixed(0)}% (${better?'better':'worse'})`; }
    const card=document.createElement('div'); card.className='card';
    card.innerHTML=`<h3>${label}</h3><div class="sub">${unit}, ${lower?'lower':'higher'} is better. ${change}</div>${svg}`;
    grid.appendChild(card);
  }
}
document.querySelectorAll('.controls button').forEach(b=>b.onclick=()=>{current=b.dataset.case;render();});
document.addEventListener('mousemove',e=>{const t=e.target.closest('[data-tip]'); if(t){tip.textContent=t.dataset.tip;tip.style.display='block';tip.style.left=Math.min(e.clientX+12, innerWidth-290)+'px';tip.style.top=(e.clientY+12)+'px';} else tip.style.display='none';});
render();
"""


def html_page(stats, crit, meta, sizes):
    cases = [c for c in CASE_LABELS if c in stats]
    buttons = "".join(f'<button data-case="{c}">{html.escape(CASE_LABELS[c])}</button>' for c in cases)
    rows = []
    for c in crit:
        cls, word = {True: ("pass", "Pass"), False: ("fail", "Fail"), None: ("na", "Not measured")}[c["passed"]]
        rows.append(f"<tr><td>{html.escape(c['label'])}</td><td class='badge {cls}'>{word}</td>"
                    f"<td>{html.escape('; '.join(c['failures']) or 'None')}</td></tr>")
    table = []
    for c in cases:
        for key, label, unit, _ in METRICS:
            s = stats[c].get(key)
            if not s:
                continue
            m, g = s.get("main"), s.get("gpui")
            table.append(f"<tr><td>{html.escape(CASE_LABELS[c])}</td><td>{html.escape(label)}</td>"
                         f"<td>{fmt(m['median'], unit) if m else 'n/a'}</td><td>{fmt(g['median'], unit) if g else 'n/a'}</td><td>{unit}</td></tr>")
    size_rows = []
    for t, v in sorted((sizes or {}).get("targets", {}).items()):
        mb, gb = v.get("mainBinary"), v.get("gpuiBinary")
        size_rows.append(f"<tr><td>{t}</td><td></td><td>{f'{mb / 1e6:.1f}' if mb else 'n/a'}</td><td>{f'{gb / 1e6:.1f}' if gb else 'n/a'}</td><td>MB</td></tr>")
    data = {"stats": {c: {k: {a: {kk: vv for kk, vv in x.items() if kk != "values"} for a, x in v.items()}
                          for k, v in stats[c].items() if not k.startswith("_")} for c in cases},
            "metrics": METRICS}
    sub = html.escape(f"main {meta.get('main', '?')} (Tauri + React) against GPUI {meta.get('gpui', '?')}, "
                      f"{meta.get('runs', '?')} runs per workflow on {meta.get('host', '?')}, {meta.get('date', '')}") if meta else ""
    return f"""<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>GPUI desktop baseline</title><style>{CSS}</style></head><body><main>
<h1>GPUI rewrite against main</h1><p class="meta">{sub}</p>
<h2>Merge criteria</h2><div class="wrap"><table class="crit"><tr><th>Criterion</th><th>Result</th><th>Where it fails</th></tr>{''.join(rows)}</table></div>
<h2>By workflow</h2>
<div class="legend"><span><span class="sw" style="background:var(--main)"></span>main (Tauri + React)</span><span><span class="sw" style="background:var(--gpui)"></span>GPUI</span><span>Bar: median. Whisker: lowest to highest run.</span></div>
<div class="controls" role="group" aria-label="Workflow">{buttons}</div>
<div class="grid" id="charts"></div>
<details><summary>Table view</summary><div class="wrap"><table class="data"><tr><th>Workflow</th><th>Metric</th><th>main</th><th>GPUI</th><th>Unit</th></tr>{''.join(table)}{''.join(size_rows)}</table></div></details>
<div class="tip" id="tip"></div>
<script type="application/json" id="data">{json.dumps(data).replace('</', '<\\/')}</script>
<script>{JS}</script></main></body></html>"""


def main():
    d, out_md, out_html = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
    rows = json.loads((d / "raw.json").read_text())
    sizes = json.loads((d / "sizes.json").read_text()) if (d / "sizes.json").exists() else None
    meta = json.loads((d / "meta.json").read_text()) if (d / "meta.json").exists() else {}
    stats = summarize(rows)
    crit = criteria(stats, sizes)
    out_md.write_text(markdown(rows, stats, sizes, meta))
    out_html.write_text(html_page(stats, crit, meta, sizes))
    for c in crit:
        print({True: "PASS", False: "FAIL", None: "N/A "}[c["passed"]], c["label"])


if __name__ == "__main__":
    main()
