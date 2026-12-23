#[derive(Clone, Copy, Debug)]
pub(crate) struct Color(pub [f32; 4]);

impl Color {
    pub const BLACK: Self = Self([0., 0., 0., 1.]);

    pub fn parse(value: &str) -> Option<Self> {
        let color: csscolorparser::Color = value.trim().parse().ok()?;
        let arr = color.to_array();
        arr.iter().all(|v| v.is_finite()).then_some(Self(arr))
    }

    pub fn alpha(self) -> f32 {
        self.0[3]
    }

    pub fn with_opacity(self, opacity: f32) -> Self {
        let [r, g, b, a] = self.0;
        Self([r, g, b, a * opacity])
    }
}

pub(crate) struct Gradient {
    pub shape: Shape,
    pub stops: Vec<(f64, Color)>,
}

/// Where a gradient's first and last colors are, in its box.
#[derive(Clone, Copy)]
pub(crate) enum Shape {
    /// Along a direction, from the first corner it reaches to the last.
    Linear([f64; 2]),
    /// Out from a point to an ellipse around it.
    Radial { center: [f64; 2], radii: [f64; 2] },
}

/// The shape of a `radial-gradient`: a circle or an ellipse, its size in pixels (a circle without one
/// reaches the furthest corner), and where its middle is.
fn radial(value: &str, width: f64, height: f64) -> Option<Shape> {
    let (size, at) = value.split_once(" at ")?;
    let place = |v: &str, whole: f64| match v.strip_suffix('%') {
        Some(share) => Some(share.parse::<f64>().ok()? / 100. * whole),
        None => v.strip_suffix("px")?.parse::<f64>().ok(),
    };
    let mut at = at.split_whitespace();
    let center = [place(at.next()?, width)?, place(at.next()?, height)?];
    let mut size = size.split_whitespace();
    let round = size.next()? == "circle";
    let sizes = size.map(|v| place(v, 0.)).collect::<Option<Vec<_>>>()?;
    let radii = match sizes[..] {
        [] if round => [center[0].max(width - center[0]).hypot(center[1].max(height - center[1])); 2],
        [reach] if round => [reach; 2],
        [x, y] if !round => [x, y],
        _ => return None,
    };
    let sound = center.iter().all(|v| v.is_finite()) && radii.iter().all(|v| v.is_finite() && *v > 0.);
    sound.then_some(Shape::Radial { center, radii })
}

fn direction(value: &str, width: f64, height: f64) -> Option<[f64; 2]> {
    if let Some(sides) = value.strip_prefix("to ") {
        let (mut x, mut y) = (0., 0.);
        for side in sides.split_whitespace() {
            match side {
                "left" => x = -1.,
                "right" => x = 1.,
                "top" => y = -1.,
                "bottom" => y = 1.,
                _ => return None,
            }
        }
        if x != 0. && y != 0. {
            return Some([x * height, y * width]);
        }
        return Some([x, y]);
    }
    for (unit, factor) in
        [("deg", std::f64::consts::PI / 180.), ("grad", std::f64::consts::PI / 200.), ("rad", 1.), ("turn", std::f64::consts::TAU)]
    {
        if let Some(number) = value.strip_suffix(unit) {
            let angle = number.parse::<f64>().ok()? * factor;
            return Some([angle.sin(), -angle.cos()]);
        }
    }
    None
}

fn split_arguments(value: &str) -> Vec<&str> {
    let mut start = 0;
    let mut depth: usize = 0;
    let mut args = Vec::new();
    for (i, ch) in value.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                args.push(value[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    args.push(value[start..].trim());
    args
}

fn stop(value: &str, length: f64) -> Option<(Color, Vec<f64>)> {
    if let Some(color) = Color::parse(value) {
        return Some((color, Vec::new()));
    }
    let color_end = value.rfind(')').map(|i| i + 1).or_else(|| value.find(char::is_whitespace))?;
    let color = Color::parse(&value[..color_end])?;
    let positions = value[color_end..]
        .split_whitespace()
        .map(|position| {
            if let Some(percent) = position.strip_suffix('%') {
                Some(percent.parse::<f64>().ok()? / 100.)
            } else if let Some(pixels) = position.strip_suffix("px") {
                Some(pixels.parse::<f64>().ok()? / length)
            } else if position == "0" {
                Some(0.)
            } else {
                None
            }
        })
        .collect::<Option<Vec<_>>>()?;
    positions.iter().all(|x| x.is_finite()).then_some((color, positions))
}

impl Gradient {
    pub fn parse(value: &str, width: f64, height: f64) -> Option<Self> {
        if !width.is_finite() || !height.is_finite() || width <= 0. || height <= 0. {
            return None;
        }
        let value = value.trim().to_ascii_lowercase();
        if let Some(inner) = value.strip_prefix("radial-gradient(") {
            let args = split_arguments(inner.strip_suffix(')')?);
            let shape = radial(args[0], width, height)?;
            let length = if let Shape::Radial { radii, .. } = shape { radii[0] } else { 1. };
            return Some(Self { shape, stops: placed(&args[1..], length)? });
        }
        let args = split_arguments(value.strip_prefix("linear-gradient(")?.strip_suffix(')')?);
        let parsed_direction = direction(args[0], width, height);
        let [dx, dy] = parsed_direction.unwrap_or([0., 1.]);
        let norm = dx.hypot(dy);
        if norm == 0. || !norm.is_finite() {
            return None;
        }
        let direction = [dx / norm, dy / norm];
        let length = direction[0].abs() * width + direction[1].abs() * height;
        if !length.is_finite() || length <= 0. {
            return None;
        }
        Some(Self { shape: Shape::Linear(direction), stops: placed(&args[usize::from(parsed_direction.is_some())..], length)? })
    }
}

/// Each stop's color and how far along it is. Ones that don't say are spread between the ones that do.
fn placed(args: &[&str], length: f64) -> Option<Vec<(f64, Color)>> {
    let mut stops = Vec::new();
    for arg in args {
        let (color, offsets) = stop(arg, length)?;
        if offsets.is_empty() {
            stops.push((None, color));
        } else {
            stops.extend(offsets.into_iter().map(|offset| (Some(offset), color)));
        }
    }
    if stops.len() < 2 {
        return None;
    }
    let last = stops.len() - 1;
    stops[0].0.get_or_insert(0.);
    stops[last].0.get_or_insert(1.);
    let mut first = 0;
    for end in 1..stops.len() {
        if let Some(offset) = stops[end].0 {
            let start = stops[first].0?;
            let offset = offset.max(start);
            let span = offset - start;
            if !span.is_finite() {
                return None;
            }
            for (i, stop) in stops[first + 1..=end].iter_mut().enumerate() {
                let pos = start + span * ((i + 1) as f64 / (end - first) as f64);
                if !pos.is_finite() {
                    return None;
                }
                stop.0 = Some(pos);
            }
            first = end;
        }
    }
    stops.into_iter().map(|(offset, color)| offset.filter(|o| o.is_finite()).map(|o| (o, color))).collect()
}
