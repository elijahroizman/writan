"""same.py <run> <out.json>: what the exported network says about a few texts, which a test in name.rs compares with Rust's."""

import json, sys, torch
from predict import load, say
from testset import written

MORE = [
    "## Slide 1: Loop\n\nRefillable *cleaning* products, [delivered](https://example.com) by bike\n\n## Slide 2\n\n- **Why:** a_b_c and `code`",
    "1. First\n2) Second\n> Quoted text here\n\n```\ncode\n```\n\n| a | b |\n| --- | --- |\n| Sales in May | 12 |",
    "Notes (draft), see www.example.com or mail@example.com\n\n“Quoted title here”\n\n"
    + "A long line goes on and on. " * 120,
    "# 二〇二六年度东部地区停车场与道路照明设施改造工程及老旧小区供水管网更新项目第三阶段实施情况的调查报告书及后续工作安排说明\n\n今年完成了主要任务。下面说明具体情况和问题。",
]

if __name__ == "__main__":
    net = load(sys.argv[1] + "/small.pt")
    texts = [d["text"] for d in written("documents.txt")] + MORE
    with torch.no_grad():
        out = [[t, *say(net, t)] for t in texts]
    json.dump([[t, n, round(v, 4)] for t, n, v in out if n], open(sys.argv[2], "w"), ensure_ascii=False, indent=1)
