//! A slide's animations as people think of them: one list of effects in the order they play, each starting on
//! a click, with the one before it or after it, and a list like it for each shape whose click starts some.
//!
//! PowerPoint keeps them in `p:timing` as time nodes in time nodes: a sequence holds what each click starts,
//! that holds what starts together, and that the effects. [`Timing::read`] takes it apart, keeping each effect
//! as it is, and [`Timing::write`] puts it together again, with the delays and ids that follow from the list.
//! What an effect does is its own markup, which whoever adds one gives ([`Op::Add`]), so there's no list of
//! kinds here: that and the player are in `src/editors/pptx/animations`.

use std::collections::{HashMap, HashSet};

use office_core::model::{Frame, FrameContent, Slide};
use office_core::xml::{
    ns::{self, A, R},
    parse_element, Element, Node,
};
use office_engine::merge;
use serde::{Deserialize, Serialize};

const P: &str = ns::P;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Start {
    #[default]
    Click,
    With,
    After,
}

/// One effect: its `p:par`.
#[derive(Clone, Debug)]
pub struct Fx {
    pub start: Start,
    el: Element,
}

/// The effects one kind of click plays: anywhere on the slide, or on the shape `trigger`.
#[derive(Clone, Debug)]
pub struct Sequence {
    pub trigger: Option<u32>,
    pub effects: Vec<Fx>,
    /// Its `p:seq`, without them. None for a new one.
    shell: Option<Element>,
}

#[derive(Clone, Debug, Default)]
pub struct Timing {
    /// The slide's own first, when it has any.
    pub sequences: Vec<Sequence>,
    /// The rest of it: what plays media, the build list, extensions.
    shell: Option<Element>,
}

fn p(local: &str) -> Element {
    Element::new(P, local)
}

fn number(el: &Element, name: &str) -> Option<u32> {
    el.attr(name)?.parse().ok()
}

/// The `p:cTn` of a time node: its own, or its behavior's.
fn ctn(el: &Element) -> Option<&Element> {
    el.child(P, "cTn").or_else(|| el.child(P, "cBhvr")?.child(P, "cTn")).or_else(|| el.child(P, "cMediaNode")?.child(P, "cTn"))
}

fn ctn_mut(el: &mut Element) -> Option<&mut Element> {
    if el.child(P, "cTn").is_some() {
        return el.child_mut(P, "cTn");
    }
    let inner = if el.child(P, "cBhvr").is_some() { "cBhvr" } else { "cMediaNode" };
    el.child_mut(P, inner)?.child_mut(P, "cTn")
}

fn children(node: &Element) -> impl Iterator<Item = &Element> {
    node.child(P, "childTnLst").into_iter().flat_map(Element::elements)
}

fn children_mut(node: &mut Element) -> impl Iterator<Item = &mut Element> {
    node.child_mut(P, "childTnLst").into_iter().flat_map(Element::elements_mut)
}

fn delay(node: &Element) -> u32 {
    let conds = node.child(P, "stCondLst").into_iter().flat_map(|l| l.children_named(P, "cond"));
    conds.filter_map(|c| number(c, "delay")).next().unwrap_or(0)
}

fn set_delay(node: &mut Element, ms: u32) {
    let list = p("stCondLst").with_child(p("cond").with_attr("", "delay", ms.to_string()));
    node.place(list, NODE);
}

/// The order of what a `p:cTn` holds.
const NODE: &[&[&str]] = &[&["stCondLst"], &["endCondLst"], &["endSync"], &["iterate"], &["childTnLst"], &["subTnLst"], &["tnLst"]];

/// How long a node runs once, from when its parent starts, with its repeats.
fn ends(node: &Element) -> u32 {
    let own = number(node, "dur").unwrap_or_else(|| children(node).filter_map(ctn).map(ends).max().unwrap_or(0));
    let twice = if node.attr("autoRev").is_some_and(|v| v == "1" || v == "true") { 2 } else { 1 };
    // Until the next click, it's as long as once: what comes after it would never start.
    let times = number(node, "repeatCount").map_or(1.0, |n| f64::from(n.max(1)) / 1000.0);
    delay(node).saturating_add((f64::from(own.saturating_mul(twice)) * times).round() as u32)
}

fn target(el: &Element) -> Option<&Element> {
    el.descendant(P, "spTgt")
}

impl Fx {
    fn node(&self) -> &Element {
        self.el.child(P, "cTn").expect("an effect is a node")
    }

    fn node_mut(&mut self) -> &mut Element {
        self.el.child_mut(P, "cTn").expect("an effect is a node")
    }

    pub fn frame(&self) -> Option<u32> {
        number(target(&self.el)?, "spid")
    }

    /// The first and last paragraph it's on, when it's on some of the shape's text.
    pub fn paragraphs(&self) -> Option<(u32, u32)> {
        let range = target(&self.el)?.path(P, &["txEl", "pRg"])?;
        Some((number(range, "st")?, number(range, "end")?))
    }

    /// The part of a chart or diagram it's on (`a:chart`, `a:dgm`).
    fn graphic(&self) -> Option<&Element> {
        target(&self.el)?.child(P, "graphicEl")?.elements().next()
    }

    /// What that part is called: `s0` for a chart's first series, `c1` for its second category, `s0c1` for a
    /// point, `bg` for what's behind them all, and a diagram's shape by its id.
    pub fn part(&self) -> Option<String> {
        part_name(self.graphic()?)
    }

    /// How the shape builds, for one of its parts.
    fn build(&self) -> Option<Build> {
        let part = self.graphic()?;
        if part.is(A, "dgm") {
            return Some(Build::Each);
        }
        Some(match part.attr("bldStep")? {
            "category" => Build::Category,
            "ptInSeries" => Build::SeriesPoints,
            "ptInCategory" => Build::CategoryPoints,
            _ => Build::Series,
        })
    }

    fn each_target(&mut self, f: &mut dyn FnMut(&mut Element)) {
        fn walk(el: &mut Element, f: &mut dyn FnMut(&mut Element)) {
            if el.is(P, "spTgt") {
                return f(el);
            }
            el.elements_mut().for_each(|e| walk(e, f));
        }
        walk(&mut self.el, f);
    }

    /// Whether its text plays a word or a letter at a time, and the milliseconds from one to the next.
    fn pieces(&self) -> Option<(Pieces, f64)> {
        let iterate = self.node().child(P, "iterate")?;
        let by = match iterate.attr("type") {
            Some("lt") => Pieces::Letters,
            Some("wd") => Pieces::Words,
            _ => return None,
        };
        let val = |name: &str| iterate.child(P, name)?.attr("val")?.trim_end_matches('%').parse::<f64>().ok();
        let gap = val("tmAbs").or_else(|| Some(val("tmPct")? / 100_000.0 * f64::from(self.length()))).unwrap_or(0.0);
        Some((by, gap.clamp(0.0, 600_000.0)))
    }

    /// How much longer it takes than one word or letter of its text does.
    fn spread(&self, frames: &[Frame]) -> u32 {
        let Some((by, gap)) = self.pieces() else { return 0 };
        let Some(frame) = self.frame().and_then(|id| frames.iter().find(|f| f.id == id)) else { return 0 };
        let (from, to) = self.paragraphs().map_or((0, usize::MAX), |(a, b)| (a as usize, b as usize));
        let texts = frame.paragraphs().into_iter().enumerate().filter(|(i, _)| (from..=to).contains(i)).map(|(_, p)| p.plain_text());
        let count: usize = texts
            .map(|t| match by {
                Pieces::Words => t.split_whitespace().count(),
                _ => t.chars().filter(|c| !c.is_whitespace()).count(),
            })
            .sum();
        (gap * count.saturating_sub(1) as f64).round() as u32
    }

    fn put_on(&mut self, frame: u32, paragraph: Option<u32>) {
        self.each_target(&mut |t| {
            t.set_attr("", "spid", frame.to_string());
            if let Some(n) = paragraph {
                let range = p("pRg").with_attr("", "st", n.to_string()).with_attr("", "end", n.to_string());
                t.children = vec![Node::Element(p("txEl").with_child(range))];
            }
        });
    }

    /// What tells it from others: its shape, which part or paragraphs of that, and which effect it is.
    fn key(&self) -> (Option<u32>, String, String, u32) {
        let class = self.node().attr("presetClass").unwrap_or_default().to_string();
        (
            self.frame(),
            self.part().unwrap_or_else(|| format!("{:?}", self.paragraphs())),
            class,
            number(self.node(), "presetID").unwrap_or(0),
        )
    }

    fn length(&self) -> u32 {
        children(self.node()).filter_map(ctn).map(ends).max().unwrap_or_else(|| number(self.node(), "dur").unwrap_or(0))
    }

    fn set_pieces(&mut self, by: Option<Pieces>, gap: Option<f64>) {
        let was = self.pieces();
        let length = f64::from(self.length().max(1));
        let percent = gap.or_else(|| was.map(|(_, gap)| gap / length * 100.0)).unwrap_or(10.0);
        let kind = match by.or(was.map(|(by, _)| by)) {
            Some(Pieces::Letters) => "lt",
            Some(Pieces::Words) => "wd",
            _ => {
                self.node_mut().remove_children(P, "iterate");
                return;
            }
        };
        let share = p("tmPct").with_attr("", "val", ((percent.clamp(0.0, 1000.0) * 1000.0).round() as u32).to_string());
        self.node_mut().place(p("iterate").with_attr("", "type", kind).with_child(share), NODE);
    }

    fn followers(&self) -> impl Iterator<Item = &Element> {
        self.node().child(P, "subTnLst").into_iter().flat_map(Element::elements)
    }

    /// Has `new` follow the effect in place of what was there of its kind.
    fn put_follower(&mut self, new: Option<Element>, kind: fn(&Element) -> bool) {
        let mut list = self.node().child(P, "subTnLst").cloned().unwrap_or_else(|| p("subTnLst"));
        list.children.retain(|n| !matches!(n, Node::Element(e) if kind(e)));
        list.children.extend(new.map(Node::Element));
        self.node_mut().remove_children(P, "subTnLst");
        if list.elements().next().is_some() {
            self.node_mut().place(list, NODE);
        }
    }

    fn after(&self) -> Option<After> {
        let el = self.followers().find(|e| dims(e))?;
        let next = ctn(el).is_some_and(|n| n.attr("masterRel") == Some("nextClick"));
        if el.is(P, "set") {
            return Some(if next { After::HideNext } else { After::Hide });
        }
        let color = el.child(P, "to")?.elements().next()?.attr("val")?.to_string();
        Some(After::Dim { color })
    }

    fn set_after(&mut self, after: &After) -> Result<(), String> {
        let node = p("cTn").with_attr("", "dur", "1").with_attr("", "fill", "hold").with_attr("", "display", "0");
        let node = |next: bool| {
            let rel = if next { "nextClick" } else { "sameClick" };
            let node = node.clone().with_attr("", "masterRel", rel).with_attr("", "afterEffect", "1");
            // At once is when the effect ends.
            let ends = p("cond").with_attr("", "evt", "end").with_attr("", "delay", "0").with_child(p("tn").with_attr("", "val", EFFECT));
            if next {
                node
            } else {
                node.with_child(p("stCondLst").with_child(ends))
            }
        };
        let on = p("tgtEl").with_child(target(&self.el).cloned().unwrap_or_else(|| p("spTgt")));
        let does = |next: bool, what: &str| {
            let names = p("attrNameLst").with_child(p("attrName").with_text(what));
            p("cBhvr").with_child(node(next)).with_child(on.clone()).with_child(names)
        };
        let hidden = |next: bool| {
            let to = p("to").with_child(p("strVal").with_attr("", "val", "hidden"));
            p("set").with_child(does(next, "style.visibility")).with_child(to)
        };
        let new = match after {
            After::None => None,
            After::Hide => Some(hidden(false)),
            After::HideNext => Some(hidden(true)),
            After::Dim { color } => {
                let hex = color.len() == 6 && color.bytes().all(|b| b.is_ascii_hexdigit());
                if !hex && !color.bytes().all(|b| b.is_ascii_alphanumeric()) || color.is_empty() {
                    return Err("That isn’t a color".into());
                }
                let to = Element::new(A, if hex { "srgbClr" } else { "schemeClr" }).with_attr("", "val", color);
                let mut does = does(true, "ppt_c");
                does.set_attr("", "override", "childStyle");
                let turn = p("animClr").with_attr("", "clrSpc", "rgb").with_attr("", "dir", "cw").with_child(does);
                Some(turn.with_child(p("to").with_child(to)))
            }
        };
        self.put_follower(new, dims);
        Ok(())
    }

    fn sound(&self) -> Option<Sound> {
        let el = self.followers().find(|e| sounds(e))?;
        if el.is(P, "cmd") {
            return Some(Sound::Stop);
        }
        let on = el.descendant(P, "sndTgt")?;
        Some(Sound::Play { media: on.attr_ns(R, "embed")?.to_string(), name: on.attr("name").unwrap_or_default().to_string() })
    }

    fn set_sound(&mut self, sound: &Sound) {
        // Both go off as the effect starts.
        let begins = p("cond").with_attr("", "evt", "begin").with_attr("", "delay", "0").with_child(p("tn").with_attr("", "val", EFFECT));
        let node = p("cTn").with_attr("", "display", "0").with_attr("", "masterRel", "sameClick");
        let node = node.with_child(p("stCondLst").with_child(begins));
        let slide = || p("tgtEl").with_child(p("sldTgt"));
        let new = match sound {
            Sound::None => None,
            Sound::Stop => {
                let does = p("cBhvr").with_child(node).with_child(slide());
                Some(p("cmd").with_attr("", "type", "evt").with_attr("", "cmd", "onstopaudio").with_child(does))
            }
            Sound::Play { media, name } => {
                let ends = p("cond").with_attr("", "evt", "onStopAudio").with_attr("", "delay", "0").with_child(slide());
                let node = node.with_child(p("endCondLst").with_child(ends));
                let on = p("sndTgt").with_attr(R, "embed", media).with_attr("", "name", name);
                Some(p("audio").with_child(p("cMediaNode").with_child(node).with_child(p("tgtEl").with_child(on))))
            }
        };
        self.put_follower(new, sounds);
    }

    /// Gives the sounds it plays the ids `name` gives for theirs, or takes them out.
    fn name_sounds(&mut self, name: &mut dyn FnMut(&str) -> Option<String>) {
        if let Some(Sound::Play { media, name: said }) = self.sound() {
            let sound = name(&media).map_or(Sound::None, |media| Sound::Play { media, name: said });
            self.set_sound(&sound);
        }
    }

    /// Runs what it does in `ms`, all of it as much slower or faster.
    fn set_length(&mut self, ms: u32) {
        let was = self.length().max(1);
        let ms = ms.clamp(1, 600_000);
        let scaled = |v: u32| ((f64::from(v) * f64::from(ms) / f64::from(was)).round() as u32).max(1);
        for node in children_mut(self.node_mut()).filter_map(ctn_mut) {
            // What only shows or hides it takes a moment, and an exit does it at its very end.
            let moment = number(node, "dur") == Some(1);
            let at = delay(node);
            if at > 0 {
                set_delay(node, if moment { scaled(at + 1) - 1 } else { scaled(at) });
            }
            if let Some(dur) = number(node, "dur").filter(|_| !moment) {
                node.set_attr("", "dur", scaled(dur).to_string());
            }
        }
    }
}

/// How much of a text an effect plays on at a time.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Pieces {
    Whole,
    Words,
    Letters,
}

/// What an effect is, for the page.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FxView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paragraphs: Option<(u32, u32)>,
    pub class: String,
    pub preset: u32,
    pub subtype: u32,
    pub start: Start,
    pub delay_ms: u32,
    pub duration_ms: u32,
    /// How many times it plays, 0 for until the next click.
    pub repeat: f64,
    /// Set when its text plays a word or a letter at a time, with how much of one's time passes before the
    /// next starts, in percent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pieces: Option<Pieces>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<f64>,
    /// How much longer all of them take than one.
    #[serde(skip_serializing_if = "is_zero")]
    pub spread_ms: u32,
    /// The part of a chart or diagram it's on ([`Fx::part`]), and how that builds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<Build>,
    /// What becomes of its shape once it has played, if anything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<After>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<Sound>,
    /// Where a motion path goes, as `p:animMotion` says it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Its `p:cTn`, for playing it.
    pub markup: String,
}

/// How a chart or diagram comes in.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Build {
    Whole,
    Series,
    Category,
    /// Each point, series by series or category by category.
    SeriesPoints,
    CategoryPoints,
    /// Each shape of a diagram, and all those of a level at once.
    Each,
    Level,
}

/// A part of a chart or diagram to animate: its `a:chart` or `a:dgm`, and whether it comes with the one before.
pub struct Part {
    pub el: Element,
    pub with: bool,
}

/// What becomes of a shape once its effect has played.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum After {
    None,
    /// It turns this color, as `RRGGBB` or a theme's name for one, with the next click.
    Dim {
        color: String,
    },
    /// It goes at once, or with the next click.
    Hide,
    HideNext,
}

/// What's heard as an effect starts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Sound {
    None,
    /// Whatever was playing stops.
    Stop,
    Play {
        media: String,
        name: String,
    },
}

fn part_name(part: &Element) -> Option<String> {
    if part.is(A, "dgm") {
        return Some(if part.attr("bldStep") == Some("bg") { "bg".into() } else { part.attr("id")?.to_string() });
    }
    let n = |name: &str| part.attr(name).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    Some(match part.attr("bldStep")? {
        "gridLegend" => "bg".into(),
        "series" => format!("s{}", n("seriesIdx")),
        "category" => format!("c{}", n("categoryIdx")),
        "ptInSeries" | "ptInCategory" => format!("s{}c{}", n("seriesIdx"), n("categoryIdx")),
        _ => return None,
    })
}

/// A part of a chart, by the numbers of its series and category. PowerPoint writes -3 where neither counts, and
/// -4 for all of them.
pub fn chart_part(step: &str, series: i64, category: i64) -> Element {
    let el = Element::new(A, "chart").with_attr("", "seriesIdx", series.to_string());
    el.with_attr("", "categoryIdx", category.to_string()).with_attr("", "bldStep", step)
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Clone, Debug, Serialize)]
pub struct SequenceView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    pub effects: Vec<FxView>,
}

impl Fx {
    fn view(&self, frames: &[Frame]) -> FxView {
        let node = self.node();
        let pieces = self.pieces();
        let motion = node.descendant(P, "animMotion");
        FxView {
            frame: self.frame().map(|f| f.to_string()),
            paragraphs: self.paragraphs(),
            class: node.attr("presetClass").unwrap_or_default().to_string(),
            preset: number(node, "presetID").unwrap_or(0),
            subtype: number(node, "presetSubtype").unwrap_or(0),
            start: self.start,
            delay_ms: delay(node),
            duration_ms: self.length(),
            repeat: match node.attr("repeatCount") {
                Some("indefinite") => 0.0,
                n => n.and_then(|n| n.parse::<f64>().ok()).map_or(1.0, |n| n / 1000.0),
            },
            pieces: pieces.map(|(by, _)| by),
            gap: pieces.map(|(_, gap)| (gap / f64::from(self.length().max(1)) * 10_000.0).round() / 100.0),
            spread_ms: self.spread(frames),
            part: self.part(),
            build: self.build(),
            after: self.after(),
            sound: self.sound(),
            path: motion.and_then(|m| m.attr("path")).map(str::to_string),
            markup: node.to_xml_string(),
        }
    }
}

/// A new effect, or what one becomes. `markup` is its `p:cTn`, whose behaviors each have an empty `p:spTgt`.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Op {
    /// Animates `frame`, or each of its paragraphs. After the others, or in place `at` of the sequence.
    Add {
        frame: u32,
        #[serde(default)]
        paragraphs: bool,
        markup: String,
        #[serde(default)]
        start: Start,
        #[serde(default)]
        trigger: Option<u32>,
        #[serde(default)]
        at: Option<usize>,
    },
    /// Gives effects another look. They start when they did, and are on what they were on.
    Replace {
        on: Vec<Place>,
        markup: String,
    },
    Set {
        on: Vec<Place>,
        #[serde(default)]
        start: Option<Start>,
        #[serde(default)]
        delay_ms: Option<u32>,
        #[serde(default)]
        duration_ms: Option<u32>,
        #[serde(default)]
        repeat: Option<f64>,
        /// How much of the text at a time, with the `gap` between them in percent of how long one takes.
        #[serde(default)]
        pieces: Option<Pieces>,
        #[serde(default)]
        gap: Option<f64>,
        #[serde(default)]
        after: Option<After>,
        #[serde(default)]
        sound: Option<Sound>,
        #[serde(default)]
        path: Option<String>,
    },
    /// Has effects be on a chart or diagram as a whole, or one like the first on each part of it.
    Build {
        on: Vec<Place>,
        by: Build,
    },
    /// Has effects be on a shape as a whole, or one like the first on `each` of its paragraphs.
    Paragraphs {
        on: Vec<Place>,
        each: bool,
    },
    /// Moves effects to place `to` among the others of the sequence.
    Move {
        on: Vec<Place>,
        to: usize,
    },
    /// Has a click on a shape start effects, or the slide's own clicks again.
    Trigger {
        on: Vec<Place>,
        trigger: Option<u32>,
    },
    Remove {
        on: Vec<Place>,
    },
}

/// An effect: its sequence, and its place there.
pub type Place = (usize, usize);

const GONE: &str = "That animation isn’t there any more";

impl Timing {
    pub fn of(slide: &Slide) -> Timing {
        slide.origin.get().and_then(|o| o.child(P, "timing")).map(Timing::read).unwrap_or_default()
    }

    pub fn read(timing: &Element) -> Timing {
        let mut out = Timing::default();
        let mut shell = timing.clone();
        let root = shell.child_mut(P, "tnLst").and_then(|l| l.child_mut(P, "par")).and_then(|p| p.child_mut(P, "cTn"));
        if let Some(list) = root.and_then(|r| r.child_mut(P, "childTnLst")) {
            let kept = std::mem::take(&mut list.children);
            for n in kept {
                let kind = |e: &Element| e.child(P, "cTn").and_then(|c| c.attr("nodeType")).map(str::to_string);
                match n {
                    Node::Element(e) if e.is(P, "seq") && kind(&e).is_some_and(|k| k == "mainSeq" || k == "interactiveSeq") => {
                        out.sequences.push(Sequence::read(e));
                    }
                    n => list.children.push(n),
                }
            }
        }
        out.sequences.sort_by_key(|s| s.trigger.is_some());
        out.shell = Some(shell);
        out
    }

    pub fn views(&self, frames: &[Frame]) -> Vec<SequenceView> {
        let view = |s: &Sequence| SequenceView {
            trigger: s.trigger.map(|t| t.to_string()),
            effects: s.effects.iter().map(|e| e.view(frames)).collect(),
        };
        self.sequences.iter().map(view).collect()
    }

    fn is_empty(&self) -> bool {
        self.sequences.iter().all(|s| s.effects.is_empty())
    }

    /// The timing for a slide with `frames`, or `None` when nothing's left of it.
    pub fn write(&self, frames: &[Frame]) -> Option<Element> {
        let media = self.shell.as_ref().and_then(|s| s.path(P, &["tnLst", "par", "cTn"])).is_some_and(|c| children(c).next().is_some());
        if self.is_empty() && !media {
            return None;
        }
        let mut timing = self.shell.clone().unwrap_or_else(|| p("timing"));
        if timing.path(P, &["tnLst", "par", "cTn"]).is_none() {
            timing.place(p("tnLst").with_child(p("par").with_child(root_node())), ORDER);
        }
        let mut sequences: Vec<Sequence> = self.sequences.iter().filter(|s| !s.effects.is_empty()).cloned().collect();
        let builds = group_builds(&mut sequences, timing.child(P, "bldLst"), frames);
        let made: Vec<Node> = sequences.into_iter().map(|s| Node::Element(s.write(frames))).collect();
        let root = timing.child_mut(P, "tnLst")?.child_mut(P, "par")?.child_mut(P, "cTn")?;
        if root.child(P, "childTnLst").is_none() {
            root.place(p("childTnLst"), NODE);
        }
        root.child_mut(P, "childTnLst")?.children.splice(0..0, made);
        renumber(&mut timing);
        timing.remove_children(P, "bldLst");
        if let Some(builds) = builds {
            timing.place(builds, ORDER);
        }
        Some(timing)
    }

    fn at(&mut self, (s, i): Place) -> Result<&mut Fx, String> {
        self.sequences.get_mut(s).and_then(|s| s.effects.get_mut(i)).ok_or_else(|| GONE.into())
    }

    /// Takes effects out, in the order they play.
    fn take(&mut self, on: &[Place]) -> Result<Vec<Fx>, String> {
        let mut places = on.to_vec();
        places.sort_unstable();
        places.dedup();
        for &place in &places {
            self.at(place)?;
        }
        let mut out: Vec<Fx> = places.iter().rev().map(|&(s, i)| self.sequences[s].effects.remove(i)).collect();
        out.reverse();
        Ok(out)
    }

    fn sequence(&mut self, trigger: Option<u32>) -> &mut Sequence {
        let found = self.sequences.iter().position(|s| s.trigger == trigger);
        let i = found.unwrap_or_else(|| {
            let at = if trigger.is_none() { 0 } else { self.sequences.len() };
            self.sequences.insert(at, Sequence { trigger, effects: Vec::new(), shell: None });
            at
        });
        &mut self.sequences[i]
    }

    /// Changes it for a slide with `frames`. Answers the places of the effects the change was about.
    /// `parts` gives those of a chart or diagram.
    pub fn change(&mut self, op: &Op, frames: &[Frame], parts: &dyn Fn(u32, Build) -> Vec<Part>) -> Result<Vec<Place>, String> {
        let there = |id: u32| frames.iter().find(|f| f.id == id).ok_or("That shape can’t be animated on its own");
        match op {
            Op::Add { frame, paragraphs, markup, start, trigger, at } => {
                let count = if *paragraphs { paragraph_count(there(*frame)?) } else { 0 };
                if let Some(t) = trigger {
                    there(*t)?;
                }
                there(*frame)?;
                let new = |start: Start, paragraph: Option<u32>| -> Result<Fx, String> {
                    let mut fx = Fx { start, el: p("par").with_child(checked(markup)?) };
                    fx.put_on(*frame, paragraph);
                    Ok(fx)
                };
                let made: Vec<Fx> = match count {
                    0 => vec![new(*start, None)?],
                    n => (0..n).map(|i| new(*start, Some(i))).collect::<Result<_, _>>()?,
                };
                let n = made.len();
                let seq = self.sequence(*trigger);
                let at = at.unwrap_or(seq.effects.len()).min(seq.effects.len());
                seq.effects.splice(at..at, made);
                let s = self.sequences.iter().position(|s| s.trigger == *trigger).unwrap_or(0);
                Ok((at..at + n).map(|i| (s, i)).collect())
            }
            Op::Replace { on, markup } => {
                let new = checked(markup)?;
                for &place in on {
                    let fx = self.at(place)?;
                    let old = std::mem::replace(&mut fx.el, p("par").with_child(new.clone()));
                    let was = target(&old).cloned();
                    fx.each_target(&mut |t| {
                        if let Some(was) = &was {
                            *t = was.clone();
                        }
                    });
                    let node = old.child(P, "cTn").expect("an effect is a node");
                    set_delay(fx.node_mut(), delay(node));
                    // How its text goes, and what follows it: a sound, or a color once it's over.
                    for name in ["iterate", "subTnLst"] {
                        if let Some(kept) = node.child(P, name) {
                            fx.node_mut().place(kept.clone(), NODE);
                        }
                    }
                    for name in ["repeatCount", "grpId"] {
                        if let Some(v) = node.attr(name) {
                            fx.node_mut().set_attr("", name, v);
                        }
                    }
                }
                Ok(on.clone())
            }
            Op::Set { on, start, delay_ms, duration_ms, repeat, pieces, gap, after, sound, path } => {
                // A diagram's shapes that come in with the first of their level still do.
                let first = on.iter().min().copied();
                let mut starts = Vec::with_capacity(on.len());
                for &place in on {
                    let fx = self.at(place)?;
                    starts.push((fx.start, fx.build() == Some(Build::Each)));
                }
                let level = starts.iter().all(|(_, each)| *each) && starts.iter().any(|(s, _)| *s != starts[0].0);
                for &place in on {
                    let fx = self.at(place)?;
                    if let Some(start) = start.filter(|_| !level || Some(place) == first || fx.start != Start::With) {
                        fx.start = start;
                    }
                    if let Some(ms) = delay_ms {
                        set_delay(fx.node_mut(), (*ms).min(600_000));
                    }
                    if let Some(ms) = duration_ms {
                        fx.set_length(*ms);
                    }
                    match repeat {
                        Some(n) if *n <= 0.0 => fx.node_mut().set_attr("", "repeatCount", "indefinite"),
                        Some(n) if *n == 1.0 => _ = fx.node_mut().remove_attr("", "repeatCount"),
                        Some(n) => fx.node_mut().set_attr("", "repeatCount", ((n.min(1000.0) * 1000.0).round() as u32).to_string()),
                        None => {}
                    }
                    if pieces.is_some() || gap.is_some() {
                        fx.set_pieces(*pieces, *gap);
                    }
                    if let Some(after) = after {
                        fx.set_after(after)?;
                    }
                    if let Some(sound) = sound {
                        fx.set_sound(sound);
                    }
                    if let Some(path) = path {
                        set_path(&mut fx.el, path)?;
                    }
                }
                Ok(on.clone())
            }
            Op::Paragraphs { on, each } => {
                let &(s, at) = on.iter().min().ok_or(GONE)?;
                let first = self.at((s, at))?.clone();
                let frame = first.frame().ok_or("That animation isn’t on a shape")?;
                let count = if *each { paragraph_count(there(frame)?) } else { 0 };
                self.take(on)?;
                let put = |paragraph: Option<u32>| {
                    let mut fx = first.clone();
                    fx.each_target(&mut |t| t.children.clear());
                    fx.put_on(frame, paragraph);
                    fx
                };
                let made: Vec<Fx> = if count == 0 { vec![put(None)] } else { (0..count).map(|i| put(Some(i))).collect() };
                let n = made.len();
                self.sequences[s].effects.splice(at..at, made);
                Ok((at..at + n).map(|i| (s, i)).collect())
            }
            Op::Build { on, by } => {
                let &(s, at) = on.iter().min().ok_or(GONE)?;
                let first = self.at((s, at))?.clone();
                let frame = first.frame().ok_or("That animation isn’t on a shape")?;
                let parts = parts(there(frame)?.id, *by);
                if parts.is_empty() && *by != Build::Whole {
                    return Err("That can’t come in part by part".into());
                }
                self.take(on)?;
                let put = |part: Option<&Part>| {
                    let mut fx = first.clone();
                    fx.node_mut().remove_attr("", "grpId");
                    fx.start = if part.is_some_and(|p| p.with) { Start::With } else { first.start };
                    fx.each_target(&mut |t| {
                        t.children = part.map(|p| Node::Element(self::p("graphicEl").with_child(p.el.clone()))).into_iter().collect();
                    });
                    fx
                };
                let made: Vec<Fx> = if parts.is_empty() { vec![put(None)] } else { parts.iter().map(|p| put(Some(p))).collect() };
                let n = made.len();
                self.sequences[s].effects.splice(at..at, made);
                Ok((at..at + n).map(|i| (s, i)).collect())
            }
            Op::Move { on, to } => {
                let s = on.first().ok_or(GONE)?.0;
                if on.iter().any(|(o, _)| *o != s) {
                    return Err("Move the animations of one list at a time".into());
                }
                let moved = self.take(on)?;
                let list = &mut self.sequences[s].effects;
                let (at, n) = ((*to).min(list.len()), moved.len());
                list.splice(at..at, moved);
                Ok((at..at + n).map(|i| (s, i)).collect())
            }
            Op::Trigger { on, trigger } => {
                if let Some(t) = trigger {
                    there(*t)?;
                }
                let moved = self.take(on)?;
                let n = moved.len();
                let seq = self.sequence(*trigger);
                let at = seq.effects.len();
                seq.effects.extend(moved);
                self.sequences.retain(|s| !s.effects.is_empty());
                let s = self.sequences.iter().position(|s| s.trigger == *trigger).unwrap_or(0);
                Ok((at..at + n).map(|i| (s, i)).collect())
            }
            Op::Remove { on } => {
                self.take(on)?;
                self.sequences.retain(|s| !s.effects.is_empty());
                Ok(Vec::new())
            }
        }
    }

    /// Leaves out the effects of shapes that aren't among `frames`, and what a click on one starts. And what plays
    /// a video or sound that isn't on the slide any more.
    fn prune(&mut self, frames: &[Frame]) -> bool {
        fn ids(frames: &[Frame], out: &mut HashSet<u32>) {
            for f in frames {
                out.insert(f.id);
                if let FrameContent::Group { frames } = &f.content {
                    ids(frames, out);
                }
            }
        }
        let there: HashSet<u32> = frames.iter().map(|f| f.id).collect();
        let mut all = HashSet::new();
        ids(frames, &mut all);
        let count = |t: &Timing| t.sequences.iter().map(|s| s.effects.len()).sum::<usize>() + t.media().count();
        let was = count(self);
        if self.media().filter_map(plays).any(|f| !all.contains(&f)) {
            self.root().children.retain(|n| !matches!(n, Node::Element(e) if plays(e).is_some_and(|f| !all.contains(&f))));
        }
        // A video in a group plays too, which nothing else in one does.
        let plays = |e: &Fx, f: u32| there.contains(&f) || command(e).is_some() && all.contains(&f);
        self.sequences.retain(|s| s.trigger.is_none_or(|t| s.effects.iter().any(|e| plays(e, t))));
        for s in &mut self.sequences {
            s.effects.retain(|e| e.frame().is_none_or(|f| plays(e, f)));
        }
        count(self) != was
    }

    /// Keeps effects on their paragraphs as those of `now` change from `was`. A new one plays as the one before
    /// it does, when all of them did.
    fn follow(&mut self, was: &Frame, now: &Frame) -> bool {
        let text = |f: &Frame| f.paragraphs().iter().map(|p| p.plain_text()).collect::<Vec<_>>();
        let (a, b) = (text(was), text(now));
        let on = |e: &Fx| e.frame() == Some(was.id) && e.paragraphs().is_some();
        if a.len() == b.len() || !self.sequences.iter().any(|s| s.effects.iter().any(on)) {
            return false;
        }
        let rest = a.len().min(b.len());
        let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let tail = a.iter().rev().zip(b.iter().rev()).take(rest - same).take_while(|(x, y)| x == y).count();
        // The paragraph someone splits or joins is the one before those that come or go.
        let head = if b.len() > a.len() { (a.len() - tail).max(same.min(a.len())) } else { b.len() - tail };
        let new_place = |i: usize| -> Option<u32> {
            if i < head.min(b.len()) {
                Some(i as u32)
            } else {
                (i + b.len()).checked_sub(a.len()).filter(|n| *n >= head && *n < b.len()).map(|n| n as u32)
            }
        };
        for s in &mut self.sequences {
            let mut out: Vec<Fx> = Vec::with_capacity(s.effects.len());
            for mut fx in std::mem::take(&mut s.effects) {
                let Some((st, end)) = fx.paragraphs().filter(|_| on(&fx)) else {
                    out.push(fx);
                    continue;
                };
                let (from, to) = (new_place(st as usize), new_place(end as usize));
                let Some(from) = from.or_else(|| (st + 1..=end).find_map(|i| new_place(i as usize))) else { continue };
                let to = to.unwrap_or(from).max(from);
                let range = |fx: &mut Fx, st: u32, end: u32| {
                    fx.each_target(&mut |t| {
                        if let Some(r) = t.child_mut(P, "txEl").and_then(|e| e.child_mut(P, "pRg")) {
                            r.set_attr("", "st", st.to_string());
                            r.set_attr("", "end", end.to_string());
                        }
                    });
                };
                range(&mut fx, from, to);
                // New ones play as the one they were put after, or before when they're the first.
                let (more, before) = (b.len().saturating_sub(a.len()), head == 0 && st == 0);
                let beside = st == end && more > 0 && (before || st as usize + 1 == head);
                let new = (0..more).filter(|_| beside).map(|i| {
                    let mut new = fx.clone();
                    range(&mut new, (head + i) as u32, (head + i) as u32);
                    new
                });
                let new: Vec<Fx> = new.collect();
                let at = if before { out.len() } else { out.len() + 1 };
                out.push(fx);
                out.splice(at..at, new);
            }
            s.effects = out;
        }
        true
    }
}

const ORDER: &[&[&str]] = &[&["tnLst"], &["bldLst"], &["extLst"]];

fn paragraph_count(frame: &Frame) -> u32 {
    match &frame.content {
        // Empty ones don't build.
        FrameContent::Shape { text: Some(body), .. } => {
            body.paragraphs.iter().rposition(|p| !p.content.is_empty()).map_or(0, |i| i as u32 + 1)
        }
        _ => 0,
    }
}

/// An effect's markup from the page, if it's one.
fn checked(markup: &str) -> Result<Element, String> {
    let node = parse_element(markup).map_err(|_| "That isn’t an animation")?;
    fn fine(el: &Element) -> bool {
        let named = |a: &office_core::xml::Attr| a.ns.is_none() || a.is_ns_decl() || el.is(P, "sndTgt") && a.local == "embed";
        (el.in_ns(P) || el.in_ns(ns::A)) && el.attrs.iter().all(named) && el.elements().all(fine)
    }
    let class = node.attr("presetClass").is_some_and(|c| matches!(c, "entr" | "exit" | "emph" | "path"));
    let ok = node.is(P, "cTn") && class && fine(&node) && children(&node).next().is_some() && target(&node).is_some();
    ok.then_some(node).ok_or_else(|| "That isn’t an animation".into())
}

fn set_path(el: &mut Element, path: &str) -> Result<(), String> {
    let fine = |c: char| c.is_ascii_digit() || "MLCZEmlcze.-+, eE".contains(c);
    if path.len() > 20_000 || !path.starts_with(['M', 'm']) || !path.chars().all(fine) {
        return Err("That isn’t a motion path".into());
    }
    fn find(el: &mut Element) -> Option<&mut Element> {
        if el.is(P, "animMotion") {
            return Some(el);
        }
        el.elements_mut().find_map(find)
    }
    let motion = find(el).ok_or("That animation has no path")?;
    motion.set_attr("", "path", path);
    // What it was turned around, and the kinds of its points, are of the old one.
    motion.remove_children(P, "rCtr");
    motion.remove_attr("", "ptsTypes");
    motion.remove_attr("", "rAng");
    Ok(())
}

impl Sequence {
    fn read(mut el: Element) -> Sequence {
        let mut effects = Vec::new();
        let node = el.child_mut(P, "cTn");
        let trigger = node
            .as_deref()
            .filter(|n| n.attr("nodeType") == Some("interactiveSeq"))
            .and_then(|n| n.child(P, "stCondLst").and_then(|l| number(l.descendant(P, "spTgt")?, "spid")));
        if let Some(list) = node.and_then(|n| n.child_mut(P, "childTnLst")) {
            for step in list.elements_mut() {
                let mut first = true;
                collect(step, &mut effects, &mut first);
            }
            list.children.clear();
        }
        Sequence { trigger, effects, shell: Some(el) }
    }

    /// Its `p:seq`: a node for what each click starts, in that one for what starts together, and in that the
    /// effects.
    fn write(self, frames: &[Frame]) -> Element {
        let trigger = self.trigger;
        let mut seq = self.shell.unwrap_or_else(|| new_sequence(trigger));
        let mut steps: Vec<Element> = Vec::new();
        // What starts together, each with when it does.
        let mut groups: Vec<(u32, Vec<Element>)> = Vec::new();
        let mut end = 0;
        let mut clicked = true;
        fn step(groups: &mut Vec<(u32, Vec<Element>)>, clicked: bool, steps: &mut Vec<Element>) {
            if groups.is_empty() {
                return;
            }
            let hold = |conds: Element, inner: Vec<Element>| {
                let mut list = p("childTnLst");
                list.children = inner.into_iter().map(Node::Element).collect();
                p("par").with_child(p("cTn").with_attr("", "fill", "hold").with_child(conds).with_child(list))
            };
            let at = |d: &str| p("stCondLst").with_child(p("cond").with_attr("", "delay", d));
            let inner = groups.drain(..).map(|(d, fx)| hold(at(&d.to_string()), fx)).collect();
            let mut conds = at("indefinite");
            if !clicked {
                // It plays as the slide comes up: once its sequence has begun.
                let begun = p("cond").with_attr("", "evt", "onBegin").with_attr("", "delay", "0");
                conds.push(begun.with_child(p("tn").with_attr("", "val", SEQUENCE)));
            }
            steps.push(hold(conds, inner));
        }
        for (i, mut fx) in self.effects.into_iter().enumerate() {
            let ends =
                delay(fx.node()).saturating_add((f64::from(fx.length().saturating_add(fx.spread(frames))) * fx.times()).round() as u32);
            // Only a click starts what a shape's click does.
            let start = if i == 0 && trigger.is_some() { Start::Click } else { fx.start };
            if start == Start::Click || i == 0 {
                step(&mut groups, clicked, &mut steps);
                clicked = start == Start::Click;
                groups.push((0, Vec::new()));
                end = 0;
            } else if start == Start::After {
                let at = groups.last().map_or(0, |(d, _)| d + end);
                groups.push((at, Vec::new()));
                end = 0;
            }
            end = end.max(ends);
            let kind = match start {
                Start::Click => "clickEffect",
                Start::With => "withEffect",
                Start::After => "afterEffect",
            };
            fx.node_mut().set_attr("", "nodeType", kind);
            if let Some((_, group)) = groups.last_mut() {
                group.push(fx.el);
            }
        }
        step(&mut groups, clicked, &mut steps);
        if let Some(node) = seq.child_mut(P, "cTn") {
            if node.child(P, "childTnLst").is_none() {
                node.place(p("childTnLst"), NODE);
            }
            let list = node.child_mut(P, "childTnLst").expect("placed above");
            list.children = steps.into_iter().map(Node::Element).collect();
        }
        seq
    }
}

impl Fx {
    fn times(&self) -> f64 {
        number(self.node(), "repeatCount").map_or(1.0, |n| f64::from(n.max(1)) / 1000.0)
    }
}

/// The effects under a node, in the order they start. Some apps don't say how one starts: then a step's first
/// is what the click starts, and the rest go with it.
fn collect(el: &Element, out: &mut Vec<Fx>, first: &mut bool) {
    let Some(node) = el.child(P, "cTn") else { return };
    if node.attr("presetClass").is_none() && children(node).any(|c| c.is(P, "par")) {
        return children(node).for_each(|c| collect(c, out, first));
    }
    let start = match node.attr("nodeType") {
        Some("clickEffect" | "clickPar") => Start::Click,
        Some("withEffect" | "withGroup") => Start::With,
        Some("afterEffect" | "afterGroup") => Start::After,
        _ if *first => Start::Click,
        _ => Start::With,
    };
    *first = false;
    // What waits for the effect itself says so without its id, which copies, and others' changes, don't have.
    let own = node.attr("presetClass").and(node.attr("id")).map(str::to_string);
    let mut el = el.clone();
    if let Some(id) = own {
        each_wait(&mut el, &mut |tn| {
            if tn.attr("val") == Some(&id) {
                tn.set_attr("", "val", EFFECT);
            }
        });
    }
    out.push(Fx { start, el });
}

fn each_wait(el: &mut Element, f: &mut dyn FnMut(&mut Element)) {
    if el.is(P, "tn") {
        f(el);
    }
    el.elements_mut().for_each(|e| each_wait(e, f));
}

/// How a video or sound on a slide plays: on a click, or by itself when it's `auto`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Playing {
    pub auto: bool,
    pub loops: bool,
    pub muted: bool,
    /// How long it is, in milliseconds.
    pub length: u32,
}

/// The shape a slide's media node (`p:video`, `p:audio`) plays.
fn plays(el: &Element) -> Option<u32> {
    (el.is(P, "video") || el.is(P, "audio")).then(|| number(target(el)?, "spid"))?
}

/// The command an effect gives a video or sound: `playFrom(0.0)`, `togglePause`.
fn command(fx: &Fx) -> Option<&str> {
    children(fx.node()).find(|e| e.is(P, "cmd") && e.attr("type") == Some("call"))?.attr("cmd")
}

fn starts(fx: &Fx, frame: u32) -> bool {
    fx.frame() == Some(frame) && command(fx).is_some_and(|c| c.starts_with("play"))
}

/// An effect that gives a video or sound a command, as PowerPoint writes it.
fn commands(frame: u32, preset: &str, cmd: &str, ms: u32) -> Fx {
    let on = p("tgtEl").with_child(p("spTgt").with_attr("", "spid", frame.to_string()));
    let does = p("cBhvr").with_child(p("cTn").with_attr("", "dur", ms.to_string()).with_attr("", "fill", "hold")).with_child(on);
    let node = p("cTn").with_attr("", "presetID", preset).with_attr("", "presetClass", "mediacall").with_attr("", "presetSubtype", "0");
    let node = node.with_attr("", "fill", "hold").with_child(p("stCondLst").with_child(p("cond").with_attr("", "delay", "0")));
    let call = p("cmd").with_attr("", "type", "call").with_attr("", "cmd", cmd).with_child(does);
    Fx { start: Start::Click, el: p("par").with_child(node.with_child(p("childTnLst").with_child(call))) }
}

impl Timing {
    /// The list its media nodes are in, made if there's none.
    fn root(&mut self) -> &mut Element {
        let timing = self.shell.get_or_insert_with(|| p("timing"));
        if timing.path(P, &["tnLst", "par", "cTn"]).is_none() {
            timing.place(p("tnLst").with_child(p("par").with_child(root_node())), ORDER);
        }
        let mut el = timing;
        for name in ["tnLst", "par", "cTn"] {
            el = el.child_mut(P, name).expect("there, or placed above");
        }
        if el.child(P, "childTnLst").is_none() {
            el.place(p("childTnLst"), NODE);
        }
        el.child_mut(P, "childTnLst").expect("placed above")
    }

    fn media(&self) -> impl Iterator<Item = &Element> {
        let root = self.shell.as_ref().and_then(|s| s.path(P, &["tnLst", "par", "cTn"]));
        root.into_iter().flat_map(children).filter(|e| plays(e).is_some())
    }

    fn playing(&self, frame: u32) -> Playing {
        let node = self.media().find(|e| plays(e) == Some(frame)).and_then(|e| e.child(P, "cMediaNode"));
        let first = self.sequences.iter().filter(|s| s.trigger.is_none()).flat_map(|s| &s.effects).find(|e| starts(e, frame));
        let repeats = |n: &Element| n.child(P, "cTn").and_then(|c| c.attr("repeatCount")).is_some_and(|r| r != "1000");
        Playing {
            auto: first.is_some_and(|e| e.start != Start::Click),
            loops: node.is_some_and(repeats),
            muted: node.and_then(|n| n.attr("mute")).and_then(office_core::units::parse_bool).unwrap_or(false),
            length: first.map_or(0, Fx::length),
        }
    }

    fn play(&mut self, frame: u32, video: bool, how: Playing) {
        let was = self.playing(frame);
        if !self.media().any(|e| plays(e) == Some(frame)) {
            let slide = p("tgtEl").with_child(p("sldTgt"));
            let ends = p("cond").with_attr("", "evt", "onStopAudio").with_attr("", "delay", "0").with_child(slide);
            let mut node = p("cTn").with_attr("", "fill", "hold").with_attr("", "display", "0");
            node.push(p("stCondLst").with_child(p("cond").with_attr("", "delay", "indefinite")));
            if !video {
                node.push(p("endCondLst").with_child(ends));
            }
            let on = p("tgtEl").with_child(p("spTgt").with_attr("", "spid", frame.to_string()));
            let media = p("cMediaNode").with_attr("", "vol", "80000").with_child(node).with_child(on);
            self.root().push(p(if video { "video" } else { "audio" }).with_child(media));
        }
        let media = self.root().elements_mut().find(|e| plays(e) == Some(frame)).and_then(|e| e.child_mut(P, "cMediaNode"));
        if let Some(media) = media {
            if how.muted != was.muted {
                crate::timing::set(media, "mute", how.muted.then_some("1"));
            }
            if let Some(node) = media.child_mut(P, "cTn").filter(|_| how.loops != was.loops) {
                crate::timing::set(node, "repeatCount", how.loops.then_some("indefinite"));
            }
        }
        if how.auto != was.auto {
            let slide = self.sequence(None);
            let at = slide.effects.iter().position(|e| starts(e, frame));
            let mut fx = at.map(|i| slide.effects.remove(i)).unwrap_or_else(|| commands(frame, "1", "playFrom(0.0)", how.length.max(1)));
            fx.start = if how.auto { Start::After } else { Start::Click };
            // By itself is as the slide comes up, before what waits for a click.
            // With a click, it doesn't hold up the others that play by themselves.
            let leading = slide.effects.iter().take_while(|e| e.start != Start::Click).count();
            let to = if how.auto { 0 } else { at.unwrap_or(0).max(leading) };
            slide.effects.insert(to, fx);
        }
    }

    /// What tells media nodes apart when two people changed them.
    fn media_items(&self) -> Vec<(u32, String)> {
        self.media()
            .filter_map(|e| {
                let mut e = e.clone();
                ctn_mut(&mut e)?.remove_attr("", "id");
                Some((plays(&e)?, e.to_xml_string()))
            })
            .collect()
    }
}

fn set(el: &mut Element, name: &str, value: Option<&str>) {
    match value {
        Some(v) => el.set_attr("", name, v),
        None => _ = el.remove_attr("", name),
    }
}

fn root_node() -> Element {
    let root = p("cTn").with_attr("", "id", "1").with_attr("", "dur", "indefinite").with_attr("", "restart", "never");
    root.with_attr("", "nodeType", "tmRoot")
}

/// How a video or sound on a slide plays.
pub(crate) fn playing(slide: &Slide, frame: u32) -> Playing {
    slide.origin.get().and_then(|o| o.child(P, "timing")).map(|t| Timing::read(t).playing(frame)).unwrap_or_default()
}

/// Has a video or sound play that way.
pub(crate) fn play(slide: &mut Slide, frame: u32, video: bool, how: Playing) {
    let mut timing = Timing::of(slide);
    timing.play(frame, video, how);
    let timing = timing.write(&slide.frames);
    put(slide, timing);
}

/// Has a new one play as PowerPoint's do: with the next click, and for a video, a click on it pauses it and goes on.
pub(crate) fn add_clip(slide: &mut Slide, frame: u32, video: bool, how: Playing) {
    let mut timing = Timing::of(slide);
    timing.sequence(None).effects.push(commands(frame, "1", "playFrom(0.0)", how.length.max(1)));
    if video {
        timing.sequence(Some(frame)).effects.push(commands(frame, "2", "togglePause", 1));
    }
    timing.play(frame, video, how);
    let timing = timing.write(&slide.frames);
    put(slide, timing);
}

/// Whether something that follows an effect dims or hides its shape.
fn dims(el: &Element) -> bool {
    (el.is(P, "set") || el.is(P, "animClr")) && ctn(el).is_some_and(|n| n.attr("afterEffect").is_some_and(|v| v == "1" || v == "true"))
}

/// Whether it's a sound, or stops one.
fn sounds(el: &Element) -> bool {
    el.is(P, "audio") || el.is(P, "cmd") && el.attr("cmd").is_some_and(|c| c.eq_ignore_ascii_case("onstopaudio"))
}

/// Stand for the id of the sequence a condition is in, and of its effect, until [`renumber`].
const SEQUENCE: &str = "sequence";
const EFFECT: &str = "effect";

fn new_sequence(trigger: Option<u32>) -> Element {
    let seq = p("seq").with_attr("", "concurrent", "1").with_attr("", "nextAc", "seek");
    let cond = |evt: &str, target: Element| {
        p("cond").with_attr("", "evt", evt).with_attr("", "delay", "0").with_child(p("tgtEl").with_child(target))
    };
    let Some(shape) = trigger else {
        let node = p("cTn").with_attr("", "dur", "indefinite").with_attr("", "nodeType", "mainSeq");
        let slide = |list: &str, evt: &str| p(list).with_child(cond(evt, p("sldTgt")));
        return seq.with_child(node).with_child(slide("prevCondLst", "onPrev")).with_child(slide("nextCondLst", "onNext"));
    };
    let on = |evt: &str| cond(evt, p("spTgt").with_attr("", "spid", shape.to_string()));
    let node = p("cTn").with_attr("", "restart", "whenNotActive").with_attr("", "fill", "hold");
    let node = node.with_attr("", "evtFilter", "cancelBubble").with_attr("", "nodeType", "interactiveSeq");
    let ends = p("endSync").with_attr("", "evt", "end").with_attr("", "delay", "0");
    let ends = ends.with_child(p("rtn").with_attr("", "val", "all"));
    let node = node.with_child(p("stCondLst").with_child(on("onClick"))).with_child(ends);
    seq.with_child(node).with_child(p("nextCondLst").with_child(on("onClick")))
}

/// Gives every time node an id, in the order they're in, and has what names one name its new one.
fn renumber(timing: &mut Element) {
    fn ids(el: &mut Element, next: &mut u32, new: &mut HashMap<String, String>, sequence: &mut String, effect: &mut String) {
        if el.is(P, "cTn") {
            let id = next.to_string();
            if el.attr("presetClass").is_some() {
                effect.clone_from(&id);
            }
            *next += 1;
            if let Some(old) = el.attr("id") {
                new.entry(old.to_string()).or_insert_with(|| id.clone());
            }
            // First, as PowerPoint has it.
            el.remove_attr("", "id");
            let at = el.attrs.iter().take_while(|a| a.is_ns_decl()).count();
            el.set_attr("", "id", &id);
            let last = el.attrs.pop().expect("just set");
            el.attrs.insert(at, last);
        }
        if el.is(P, "seq") {
            // Its own node is the next.
            *sequence = next.to_string();
        }
        if el.is(P, "tn") && el.attr("val") == Some(SEQUENCE) {
            el.set_attr("", "val", format!("={sequence}"));
        }
        if el.is(P, "tn") && el.attr("val") == Some(EFFECT) {
            el.set_attr("", "val", format!("={effect}"));
        }
        el.elements_mut().for_each(|e| ids(e, next, new, sequence, effect));
    }
    fn names(el: &mut Element, new: &HashMap<String, String>) {
        if el.is(P, "tn") {
            if let Some(val) = el.attr("val").map(str::to_string) {
                let to = val.strip_prefix('=').map(str::to_string).or_else(|| new.get(&val).cloned());
                el.set_attr("", "val", to.unwrap_or(val));
            }
        }
        el.elements_mut().for_each(|e| names(e, new));
    }
    let mut new = HashMap::new();
    ids(timing, &mut 1, &mut new, &mut String::new(), &mut String::new());
    names(timing, &new);
}

/// Numbers the effects of each shape with text (`grpId`), and lists how that builds with each: all at once or
/// by paragraph (`p:bldLst`). What the list says about anything else stays while that's animated.
fn group_builds(sequences: &mut [Sequence], old: Option<&Element>, frames: &[Frame]) -> Option<Element> {
    let with_text = |id: u32| frames.iter().find(|f| f.id == id && matches!(f.content, FrameContent::Shape { text: Some(_), .. }));
    let mut used: HashMap<u32, HashSet<u32>> = HashMap::new();
    for fx in sequences.iter().flat_map(|s| &s.effects) {
        if let (Some(f), Some(g)) = (fx.frame(), number(fx.node(), "grpId")) {
            used.entry(f).or_default().insert(g);
        }
    }
    // Charts and diagrams.
    let raw = |f: &Frame| matches!(&f.content, FrameContent::Raw { xml, .. } if xml.is(P, "graphicFrame") || xml.descendant(P, "graphicFrame").is_some());
    let graphic = |id: u32| frames.iter().any(|f| f.id == id && raw(f));
    let mut parts: HashMap<u32, Vec<Element>> = HashMap::new();
    let mut wanted: Vec<(u32, u32, bool)> = Vec::new();
    // The paragraphs of one build are together.
    let mut last: Option<(u32, String, u32, u32)> = None;
    for fx in sequences.iter_mut().flat_map(|s| &mut s.effects) {
        let Some(frame) = fx.frame().filter(|f| with_text(*f).is_some() || graphic(*f)) else { continue };
        let by = fx.paragraphs().is_some() || fx.graphic().is_some();
        if let Some(part) = fx.graphic() {
            parts.entry(frame).or_default().push(part.clone());
        }
        let (_, _, class, preset) = fx.key();
        let group = number(fx.node(), "grpId").unwrap_or_else(|| {
            let along = last.as_ref().filter(|(f, c, p, _)| by && *f == frame && *c == class && *p == preset).map(|l| l.3);
            let used = used.entry(frame).or_default();
            let group = along.unwrap_or_else(|| (0..).find(|g| !used.contains(g)).unwrap_or(0));
            used.insert(group);
            fx.node_mut().set_attr("", "grpId", group.to_string());
            group
        });
        last = by.then_some((frame, class, preset, group));
        match wanted.iter_mut().find(|(f, g, _)| (*f, *g) == (frame, group)) {
            Some(w) => w.2 |= by,
            None => wanted.push((frame, group, by)),
        }
    }
    let animated: HashSet<u32> = sequences.iter().flat_map(|s| &s.effects).filter_map(Fx::frame).collect();
    let mut list = p("bldLst");
    for b in old.into_iter().flat_map(Element::elements) {
        let Some(frame) = number(b, "spid") else { continue };
        let key = number(b, "grpId").map(|g| (frame, g));
        let i = wanted.iter().position(|(f, g, _)| Some((*f, *g)) == key);
        if let (true, Some(i)) = (b.is(P, "bldP"), i) {
            let (.., by) = wanted.remove(i);
            let mut b = b.clone();
            match (by, b.attr("build").is_some()) {
                (true, false) => b.set_attr("", "build", "p"),
                (false, true) => _ = b.remove_attr("", "build"),
                _ => {}
            }
            list.push(b);
        } else if let (true, Some(i)) = (b.is(P, "bldGraphic") && graphic(frame), i) {
            let (.., by) = wanted.remove(i);
            let new = graphic_build(frame, by, b.attr("grpId"), &parts);
            let how = |b: &Element| b.path(P, &["bldSub"]).and_then(|s| s.elements().next()?.attr("bld").map(str::to_string));
            // A diagram's says how PowerPoint offers it.
            let same = how(b) == how(&new) || by && parts.get(&frame).is_some_and(|p| p[0].is(A, "dgm")) && how(b).is_some();
            list.push(if same { b.clone() } else { new });
        } else if !b.is(P, "bldP") && !graphic(frame) && animated.contains(&frame) {
            list.push(b.clone());
        }
    }
    for (frame, group, by) in wanted {
        if graphic(frame) {
            list.push(graphic_build(frame, by, Some(&group.to_string()), &parts));
            continue;
        }
        let mut b = p("bldP").with_attr("", "spid", frame.to_string()).with_attr("", "grpId", group.to_string());
        if by {
            b.set_attr("", "build", "p");
        } else if with_text(frame).is_some_and(|f| {
            f.shape.fill.is_some() || f.shape.line.is_some() || f.origin.get().is_some_and(|o| o.child(P, "style").is_some())
        }) {
            // What's behind the text goes with it.
            b.set_attr("", "animBg", "1");
        }
        list.push(b);
    }
    (!list.children.is_empty()).then_some(list)
}

/// How a chart or diagram builds, for the list: as one, or `by` its parts.
fn graphic_build(frame: u32, by: bool, group: Option<&str>, parts: &HashMap<u32, Vec<Element>>) -> Element {
    let out = p("bldGraphic").with_attr("", "spid", frame.to_string()).with_attr("", "grpId", group.unwrap_or("0"));
    let parts = parts.get(&frame).map(Vec::as_slice).unwrap_or_default();
    let Some(step) = parts.iter().find(|p| part_name(p).as_deref() != Some("bg")).or(parts.first()).filter(|_| by) else {
        return out.with_child(p("bldAsOne"));
    };
    let how = if step.is(A, "dgm") {
        Element::new(A, "bldDgm").with_attr("", "bld", "one")
    } else {
        let bld = match step.attr("bldStep") {
            Some("category") => "category",
            Some("ptInSeries") => "seriesEl",
            Some("ptInCategory") => "categoryEl",
            _ => "series",
        };
        let el = Element::new(A, "bldChart").with_attr("", "bld", bld);
        // It says so when what's behind the parts isn't animated.
        if parts.iter().any(|p| part_name(p).as_deref() == Some("bg")) {
            el
        } else {
            el.with_attr("", "animBg", "0")
        }
    };
    out.with_child(p("bldSub").with_child(how))
}

// ---- on a slide ----

const SLIDE: &[&[&str]] = &[&["cSld"], &["clrMapOvr"], &["transition", "AlternateContent"], &["timing"], &["extLst"]];

pub fn put(slide: &mut Slide, timing: Option<Element>) {
    let mut root = slide.origin.get().cloned().unwrap_or_else(|| p("sld"));
    root.remove_children(P, "timing");
    if let Some(timing) = timing {
        root.place(timing, SLIDE);
    }
    slide.origin = office_core::model::Origin::new(root);
}

/// Whether a slide has any animations.
pub(crate) fn animates(slide: &Slide) -> bool {
    fn any(el: &Element) -> bool {
        el.attr("presetClass").is_some() || el.elements().any(any)
    }
    slide.origin.get().and_then(|o| o.child(P, "timing")).is_some_and(any)
}

/// The charts and diagrams a slide animates part by part, and how they build.
pub(crate) fn built(slide: &Slide) -> HashMap<u32, Build> {
    if !has(slide) {
        return HashMap::new();
    }
    let effects = Timing::of(slide).sequences.into_iter().flat_map(|s| s.effects);
    let mut out = HashMap::new();
    for e in effects {
        // What's behind the parts doesn't say which they are.
        let known = e.part().is_some_and(|p| p != "bg");
        if let Some((frame, build)) = e.frame().zip(e.build()) {
            if known || !out.contains_key(&frame) {
                out.insert(frame, build);
            }
        }
    }
    out
}

fn has(slide: &Slide) -> bool {
    slide.origin.get().is_some_and(|o| o.child(P, "timing").is_some())
}

/// Has the animations of a chart built by its parts go on doing that when those become `now`: a new one comes in
/// as the one before it does, and those of parts that are gone go.
pub(crate) fn rebuild(slide: &mut Slide, frame: u32, was: &[Part], now: &[Part]) {
    let names = |parts: &[Part]| parts.iter().filter_map(|p| part_name(&p.el)).collect::<Vec<_>>();
    let (old, new) = (names(was), names(now));
    // More parts than there may be: it stays as it was.
    if old == new || new.is_empty() {
        return;
    }
    let mut timing = Timing::of(slide);
    for s in &mut timing.sequences {
        s.effects.retain(|e| e.frame() != Some(frame) || e.part().is_none_or(|p| new.contains(&p) || !old.contains(&p)));
        for (i, _) in new.iter().enumerate().skip(1).filter(|(_, n)| !old.contains(n)) {
            let on = |e: &Fx, part: &String| e.frame() == Some(frame) && e.part().as_ref() == Some(part);
            // From the last, so those before keep their places.
            for at in (0..s.effects.len()).rev().filter(|&at| on(&s.effects[at], &new[i - 1])).collect::<Vec<_>>() {
                let mut fx = s.effects[at].clone();
                fx.each_target(&mut |t| t.children = vec![Node::Element(p("graphicEl").with_child(now[i].el.clone()))]);
                s.effects.insert(at + 1, fx);
            }
        }
    }
    timing.sequences.retain(|s| !s.effects.is_empty());
    let timing = timing.write(&slide.frames);
    put(slide, timing);
}

/// Has a slide's animations go with its shapes and paragraphs after a change to it.
pub(crate) fn follow(was: &Slide, now: &mut Slide) {
    if !has(now) {
        return;
    }
    let shapes = |s: &Slide| s.frames.iter().map(|f| f.id).collect::<HashSet<u32>>();
    let gone = shapes(was).iter().any(|id| !shapes(now).contains(id));
    let retyped: Vec<(&Frame, &Frame)> = now
        .frames
        .iter()
        .filter_map(|n| Some((was.frames.iter().find(|w| w.id == n.id)?, n)))
        .filter(|(w, n)| w.paragraphs().len() != n.paragraphs().len())
        .collect();
    if !gone && retyped.is_empty() {
        return;
    }
    let mut timing = Timing::of(now);
    let mut changed = gone && timing.prune(&now.frames);
    for (w, n) in retyped {
        changed |= timing.follow(w, n);
    }
    if changed {
        let timing = timing.write(&now.frames);
        put(now, timing);
    }
}

/// The effects of shapes, as text, for copies of those: which shape by its place in `ids`, and how it starts.
/// `sound` gives what each is to call a sound it plays.
pub(crate) fn copied(slide: &Slide, ids: &[u32], sound: &mut dyn FnMut(&str) -> Option<String>) -> Vec<(usize, Start, String)> {
    let mut out = Vec::new();
    for s in Timing::of(slide).sequences.into_iter().filter(|s| s.trigger.is_none()) {
        for mut e in s.effects {
            let Some(i) = ids.iter().position(|id| Some(*id) == e.frame()) else { continue };
            e.name_sounds(sound);
            out.push((i, e.start, e.node().to_xml_string()));
        }
    }
    out
}

/// Goes through the sounds of an effect that was copied.
pub(crate) fn sounds_in(markup: &str, f: &mut dyn FnMut(&str) -> Option<String>) {
    if let Ok(node) = checked(markup) {
        Fx { start: Start::Click, el: p("par").with_child(node) }.name_sounds(f);
    }
}

/// The media the sounds of a slide's animations are, when they name them.
pub(crate) fn sounds_named(slide: &Slide) -> Vec<String> {
    let effects = Timing::of(slide).sequences.into_iter().flat_map(|s| s.effects);
    let media = effects.filter_map(|e| match e.sound() {
        Some(Sound::Play { media, .. }) => Some(media),
        _ => None,
    });
    media.filter_map(|m| office_core::formats::common::from_media_ref(&m).map(str::to_string)).collect()
}

/// Has copies move as what they're copies of does, after everything else.
pub(crate) fn paste(slide: &mut Slide, effects: &[(usize, Start, String)], ids: &[u32], sound: &mut dyn FnMut(&str) -> Option<String>) {
    let mut timing = Timing::of(slide);
    let mut any = false;
    for (i, start, markup) in effects {
        let (Some(&id), Ok(mut node)) = (ids.get(*i), checked(markup)) else { continue };
        node.remove_attr("", "grpId");
        let mut fx = Fx { start: *start, el: p("par").with_child(node) };
        fx.each_target(&mut |t| t.set_attr("", "spid", id.to_string()));
        fx.name_sounds(sound);
        timing.sequence(None).effects.push(fx);
        any = true;
    }
    if any {
        let timing = timing.write(&slide.frames);
        put(slide, timing);
    }
}

/// One effect for merging: what tells it from the others, and all it says.
#[derive(Clone, Debug, PartialEq, Serialize)]
struct Item {
    key: String,
    trigger: Option<u32>,
    start: Start,
    markup: String,
}

fn items(timing: &Timing) -> Vec<Item> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for s in &timing.sequences {
        for e in &s.effects {
            let base = format!("{:?}", e.key());
            let n = seen.entry(base.clone()).or_default();
            *n += 1;
            let mut el = e.el.clone();
            fn bare(el: &mut Element) {
                if el.is(P, "cTn") {
                    el.remove_attr("", "id");
                    el.remove_attr("", "nodeType");
                }
                el.elements_mut().for_each(bare);
            }
            bare(&mut el);
            out.push(Item { key: format!("{base}{n}"), trigger: s.trigger, start: e.start, markup: el.to_xml_string() });
        }
    }
    out
}

/// The animations of a slide two people changed at once, for its `frames` with both changes. Effects merge as
/// shapes do, one by one: `None` when both changed the same one, or put them in another order.
pub(crate) fn merged(base: &Slide, ours: &Slide, theirs: &Slide, frames: &[Frame], prefer: bool) -> Option<Option<Element>> {
    let own = |s: &Slide| s.origin.get().and_then(|o| o.child(P, "timing")).cloned();
    let (b, o, t) = (own(base), own(ours), own(theirs));
    let same = |a: &Option<Element>, b: &Option<Element>| match (a, b) {
        (Some(a), Some(b)) => a.same_content(b),
        (a, b) => a.is_none() && b.is_none(),
    };
    let mut timing = if same(&b, &t) || same(&o, &t) {
        o.as_ref().map(Timing::read)
    } else if same(&b, &o) {
        t.as_ref().map(Timing::read)
    } else {
        // What a shape did that one of them deleted isn't there to disagree on.
        let [b, o, t] = [&b, &o, &t].map(|e| {
            let mut timing = e.as_ref().map(Timing::read).unwrap_or_default();
            timing.prune(frames);
            timing
        });
        let list = merge::keyed(&items(&b), &items(&o), &items(&t), |i| i.key.clone(), |b, o, t| merge::pick(b, o, t, prefer), prefer)?;
        let mut out = Timing { sequences: Vec::new(), shell: o.shell.clone().or(t.shell.clone()) };
        for seq in o.sequences.iter().chain(&t.sequences) {
            if !out.sequences.iter().any(|s| s.trigger == seq.trigger) {
                out.sequences.push(Sequence { effects: Vec::new(), ..seq.clone() });
            }
        }
        for item in list {
            let el = parse_element(&item.markup).ok()?;
            out.sequence(item.trigger).effects.push(Fx { start: item.start, el });
        }
        let pick = |b: &(u32, String), o: &(u32, String), t: &(u32, String)| merge::pick(b, o, t, prefer);
        let media = merge::keyed(&b.media_items(), &o.media_items(), &t.media_items(), |m| m.0, pick, prefer)?;
        if !media.is_empty() || out.media().next().is_some() {
            let list = out.root();
            list.children.retain(|n| !matches!(n, Node::Element(e) if plays(e).is_some()));
            for (_, markup) in media {
                list.push(parse_element(&markup).ok()?);
            }
        }
        Some(out)
    };
    // One changed what's animated while the other deleted the shape.
    let changed = timing.as_mut().is_some_and(|t| t.prune(frames));
    Some(match timing {
        Some(timing) if changed || !(same(&b, &t) || same(&o, &t) || same(&b, &o)) => timing.write(frames),
        _ if same(&b, &t) || same(&o, &t) => o,
        _ => t,
    })
}

#[cfg(test)]
#[path = "timing_tests.rs"]
mod tests;
