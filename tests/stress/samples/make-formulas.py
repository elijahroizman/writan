# Writes formulas.tex, which `pdflatex formulas.tex` turns into formulas.pdf: seven pages of prose with formulas.
import random

rng = random.Random(4)
W = "the of a model gives each value over its range while we take one part from another and show that this bound holds for every step in between so the result follows with no more than what was assumed before it".split()


def words(n):
    s = [rng.choice(W) for _ in range(n)]
    s[0] = s[0].capitalize()
    return " ".join(s)


IN = [
    r"$x_i^2 + y_i$",
    r"$\alpha \le \beta$",
    r"$f(x) = \frac{1}{2}x$",
    r"$\|w\|_2$",
    r"$p(z \mid x)$",
    r"$\nabla f$",
    r"$O(n \log n)$",
    r"$\theta_{t+1}$",
    r"$x \in \mathbb{R}^d$",
    r"$\epsilon$",
]
OUT = [
    r"\mathcal{L}(\theta) = \sum_{i=1}^{n} \log p_\theta(x_i \mid z_i) - \lambda \|\theta\|_2^2",
    r"x_{t+1} = x_t - \eta \frac{\hat{m}_t}{\sqrt{\hat{v}_t} + \epsilon}",
    r"\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}",
    r"A = \begin{pmatrix} a_{11} & a_{12} \\ a_{21} & a_{22} \end{pmatrix}",
    r"\left( \sum_{k=1}^{n} a_k b_k \right)^2 \le \left( \sum_{k=1}^{n} a_k^2 \right) \left( \sum_{k=1}^{n} b_k^2 \right)",
    r"f(x) = \begin{cases} x^2 & x > 0 \\ 0 & \text{otherwise} \end{cases}",
]
o = [
    r"\documentclass[10pt]{article}\usepackage{amsmath,amssymb}\title{A paper with formulas in it}\author{Writan}\date{}\begin{document}\maketitle"
]
for s in range(8):
    o.append(r"\section{%s}" % words(4))
    for p in range(4):
        t = []
        for _ in range(5):
            t.append(words(rng.randint(6, 10)) + " " + rng.choice(IN) + " " + words(rng.randint(3, 7)).lower() + ".")
        o.append(" ".join(t))
        if p != 1:
            o.append(r"\begin{equation}%s\end{equation}" % rng.choice(OUT))
o.append(r"\end{document}")
open("formulas.tex", "w").write("\n\n".join(o))
