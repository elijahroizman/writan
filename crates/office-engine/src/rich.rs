//! Text on its way from one kind of document to another, or to and from another app: what its paragraphs and words look
//! like, worked out, without the styles and layouts that say so. The page writes it as HTML and reads HTML into it
//! (`src/lib/richText.ts`). Within one format, text is copied as that format's own content instead.

use office_core::drawing::{Color, Rgb};
use office_core::model::{Align, Baseline, Inline, Link, Paragraph, Run, RunProps, Strike};
use office_core::units::FontSize;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RichPara {
    pub runs: Vec<RichRun>,
    /// `center`, `right` or `justify`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<RichList>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RichList {
    pub numbered: bool,
    /// How deep, from 0.
    pub level: u8,
}

/// Words that look alike. A line feed in them is a line break. What isn't said is up to wherever they go.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RichRun {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// In points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strike: Option<bool>,
    /// `rrggbb`. None for the ink of wherever it goes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<String>,
    /// `super` or `sub`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

impl RichRun {
    /// A run that looks as `props` says, with its colors as `hex` has them.
    pub fn of(text: String, props: &RunProps, link: Option<&Link>, hex: &dyn Fn(&Color) -> String) -> RichRun {
        RichRun {
            text,
            font: props.font.clone(),
            size: props.size.map(FontSize::points),
            bold: Some(props.bold == Some(true)),
            italic: Some(props.italic == Some(true)),
            underline: Some(props.underline.as_deref().is_some_and(|u| u != "none")),
            strike: Some(props.strike.is_some_and(|s| s != Strike::None)),
            color: props.color.as_ref().map(hex),
            highlight: props.highlight.as_ref().map(hex),
            script: props.baseline.map(|b| if b == Baseline::Superscript { "super" } else { "sub" }.to_string()),
            link: link.and_then(|l| l.url.clone()),
        }
    }

    /// A link gets its color and line from where it goes.
    pub fn to_run(&self) -> Run {
        let color = |c: &Option<String>| c.as_deref().and_then(Rgb::parse).map(Color::rgb);
        let props = RunProps {
            font: self.font.clone().filter(|f| !f.is_empty()),
            size: self.size.filter(|s| s.is_finite()).map(|s| FontSize::from_points(s.clamp(1.0, 1638.0))),
            bold: self.bold,
            italic: self.italic,
            underline: self.underline.filter(|_| self.link.is_none()).map(|on| if on { "single" } else { "none" }.to_string()),
            strike: self.strike.map(|on| if on { Strike::Single } else { Strike::None }),
            color: color(&self.color).filter(|_| self.link.is_none()),
            highlight: color(&self.highlight),
            baseline: self.script.as_deref().map(|s| if s == "sub" { Baseline::Subscript } else { Baseline::Superscript }),
            ..Default::default()
        };
        let link = self.link.clone().map(|url| Box::new(Link { url: Some(url), ..Default::default() }));
        Run { text: self.text.clone(), props, link, ..Default::default() }
    }
}

impl RichPara {
    /// Adds words, to the ones before when they look the same.
    pub fn push(&mut self, run: RichRun) {
        if run.text.is_empty() {
            return;
        }
        match self.runs.last_mut() {
            Some(last) if (RichRun { text: String::new(), ..last.clone() }) == (RichRun { text: String::new(), ..run.clone() }) => {
                last.text.push_str(&run.text);
            }
            _ => self.runs.push(run),
        }
    }

    pub fn set_align(&mut self, align: Option<Align>) {
        self.align = match align {
            Some(Align::Center) => Some("center".into()),
            Some(Align::Right) => Some("right".into()),
            Some(Align::Justify | Align::Distribute) => Some("justify".into()),
            _ => None,
        };
    }

    /// The paragraph without its list, which each format makes in its own way.
    pub fn to_paragraph(&self) -> Paragraph {
        let mut p = Paragraph { content: self.runs.iter().map(|r| Inline::Text(r.to_run())).collect(), ..Default::default() };
        p.props.align = match self.align.as_deref() {
            Some("center") => Some(Align::Center),
            Some("right") => Some(Align::Right),
            Some("justify") => Some(Align::Justify),
            _ => None,
        };
        p.props.level = self.list.map(|l| l.level.min(8));
        p
    }
}
