//! Complex numbers, which Excel keeps as text: `3+4i`.

type Answer = Result<Complex, &'static str>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Complex {
    pub re: f64,
    pub im: f64,
}

pub(crate) const fn complex(re: f64, im: f64) -> Complex {
    Complex { re, im }
}

const ONE: Complex = complex(1.0, 0.0);

/// `3+4i`, `-2.5j`, `i` or `7`, and which of `i` and `j` it has.
pub(crate) fn read(text: &str) -> Result<(Complex, Option<char>), &'static str> {
    let number = |s: &str| -> Result<f64, &'static str> {
        let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
        if !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            return Err("#NUM!");
        }
        s.parse().map_err(|_| "#NUM!")
    };
    let text = text.trim();
    let Some(suffix @ ('i' | 'j')) = text.chars().last() else { return Ok((complex(number(text)?, 0.0), None)) };
    let body = &text[..text.len() - 1];
    let bytes = body.as_bytes();
    // The last sign that isn't an exponent's splits the parts.
    let split = (1..bytes.len()).rev().find(|&i| matches!(bytes[i], b'+' | b'-') && !matches!(bytes[i - 1], b'e' | b'E')).unwrap_or(0);
    let (re, im) = body.split_at(split);
    let im = match im {
        "" | "+" => 1.0,
        "-" => -1.0,
        im => number(im)?,
    };
    Ok((complex(if re.is_empty() { 0.0 } else { number(re)? }, im), Some(suffix)))
}

impl Complex {
    pub fn write(self, suffix: char) -> Result<String, &'static str> {
        if !self.re.is_finite() || !self.im.is_finite() {
            return Err("#NUM!");
        }
        let show = crate::eval::number_text;
        if self.im == 0.0 {
            return Ok(show(self.re));
        }
        let im = if self.im == 1.0 {
            String::new()
        } else if self.im == -1.0 {
            "-".into()
        } else {
            show(self.im)
        };
        if self.re == 0.0 {
            return Ok(format!("{im}{suffix}"));
        }
        Ok(format!("{}{}{im}{suffix}", show(self.re), if self.im > 0.0 { "+" } else { "" }))
    }

    pub fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }

    /// The angle, which 0 has none of.
    pub fn angle(self) -> Result<f64, &'static str> {
        if self.re == 0.0 && self.im == 0.0 {
            Err("#DIV/0!")
        } else {
            Ok(self.im.atan2(self.re))
        }
    }

    pub fn add(self, o: Complex) -> Complex {
        complex(self.re + o.re, self.im + o.im)
    }

    pub fn sub(self, o: Complex) -> Complex {
        complex(self.re - o.re, self.im - o.im)
    }

    pub fn mul(self, o: Complex) -> Complex {
        complex(self.re * o.re - self.im * o.im, self.re * o.im + self.im * o.re)
    }

    pub fn div(self, o: Complex) -> Answer {
        let size = o.re * o.re + o.im * o.im;
        if size == 0.0 {
            return Err("#NUM!");
        }
        Ok(complex((self.re * o.re + self.im * o.im) / size, (self.im * o.re - self.re * o.im) / size))
    }

    fn exp(self) -> Complex {
        let size = self.re.exp();
        complex(size * self.im.cos(), size * self.im.sin())
    }

    fn ln(self) -> Answer {
        if self.abs() == 0.0 {
            return Err("#NUM!");
        }
        Ok(complex(self.abs().ln(), self.angle()?))
    }

    fn sin(self) -> Complex {
        complex(self.re.sin() * self.im.cosh(), self.re.cos() * self.im.sinh())
    }

    fn cos(self) -> Complex {
        complex(self.re.cos() * self.im.cosh(), -self.re.sin() * self.im.sinh())
    }

    fn sinh(self) -> Complex {
        complex(self.re.sinh() * self.im.cos(), self.re.cosh() * self.im.sin())
    }

    fn cosh(self) -> Complex {
        complex(self.re.cosh() * self.im.cos(), self.re.sinh() * self.im.sin())
    }

    pub fn power(self, n: f64) -> Answer {
        if self.abs() == 0.0 {
            return if n > 0.0 { Ok(complex(0.0, 0.0)) } else { Err("#NUM!") };
        }
        let (size, angle) = (self.abs().powf(n), self.angle()? * n);
        Ok(complex(size * angle.cos(), size * angle.sin()))
    }

    /// The function of one complex number called `name`.
    pub fn apply(self, name: &str) -> Answer {
        Ok(match name {
            "IMCONJUGATE" => complex(self.re, -self.im),
            "IMEXP" => self.exp(),
            "IMLN" => self.ln()?,
            "IMLOG10" | "IMLOG2" => {
                let ln = self.ln()?;
                let base = if name == "IMLOG2" { std::f64::consts::LN_2 } else { std::f64::consts::LN_10 };
                complex(ln.re / base, ln.im / base)
            }
            "IMSQRT" => {
                if self.abs() == 0.0 {
                    return Ok(self);
                }
                let (size, half) = (self.abs().sqrt(), self.angle()? / 2.0);
                complex(size * half.cos(), size * half.sin())
            }
            "IMSIN" => self.sin(),
            "IMCOS" => self.cos(),
            "IMTAN" => self.sin().div(self.cos())?,
            "IMCOT" => self.cos().div(self.sin())?,
            "IMSEC" => ONE.div(self.cos())?,
            "IMCSC" => ONE.div(self.sin())?,
            "IMSINH" => self.sinh(),
            "IMCOSH" => self.cosh(),
            "IMSECH" => ONE.div(self.cosh())?,
            _ => ONE.div(self.sinh())?,
        })
    }
}
