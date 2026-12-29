//! Videos and sounds on a slide. Each is a picture, its poster, that says which file it plays (`a:videoFile` or
//! `a:audioFile`, and `p14:media`). How it plays is in the slide's timing ([`crate::timing::Playing`]).

use office_core::drawing::{ShapeProps, Xfrm};
use office_core::formats::common::{clip_attr, media_ref, rel_attr, P14};
use office_core::model::{Frame, FrameContent, Origin, Slide};
use office_core::opc::Package;
use office_core::xml::{ns, Element};
use serde::{Deserialize, Serialize};

use super::commands::{new_frame, picture_content, px_emu};
use super::{draw, find_frame_mut, SlidesView};
use crate::timing::{self, Playing};

/// PowerPoint's extension for what 2010 and later know of a video or sound.
const MEDIA_EXT: &str = "{DAA4B4D4-6D71-4841-9C94-3DE7FCFB9230}";

/// A video or sound, for the inspector and to play it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub video: bool,
    /// Its bytes' media id, when it's in the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
    /// Where it is, when it isn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// How much of its start and its end is left out, in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trim: Option<[f64; 2]>,
    #[serde(flatten)]
    pub playing: Playing,
}

/// A new one: its media ids, how big its poster is in pixels, and how long it plays.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewClip {
    pub video: bool,
    pub media: String,
    pub poster: String,
    pub width: f64,
    pub height: f64,
    pub length: f64,
    pub name: String,
}

fn files(f: &Frame) -> impl Iterator<Item = &Element> {
    fn walk<'a>(el: &'a Element, out: &mut Vec<&'a Element>) {
        if clip_attr(el).is_some() {
            out.push(el);
        }
        el.elements().for_each(|e| walk(e, out));
    }
    let mut out = Vec::new();
    if let FrameContent::Picture { .. } = f.content {
        f.origin.get().and_then(|o| o.path(ns::P, &["nvPicPr", "nvPr"])).into_iter().for_each(|nv| walk(nv, &mut out));
    }
    out.into_iter()
}

/// Whether a frame is a video, or a sound. `None` for one that's neither.
pub(super) fn is_video(f: &Frame) -> Option<bool> {
    files(f).find_map(|e| match clip_attr(e)?.0 {
        "video" => Some(true),
        "audio" => Some(false),
        _ => None,
    })
}

/// Whether a frame or anything inside a group is a video or sound.
pub(super) fn has_clip(f: &Frame) -> bool {
    is_video(f).is_some() || matches!(&f.content, FrameContent::Group { frames } if frames.iter().any(has_clip))
}

/// The media its files are, as its markup names them: by relationships of `part`, or itself.
pub(super) fn clip_of(doc: &office_core::model::Document, part: Option<&str>, slide: &Slide, f: &Frame) -> Option<Clip> {
    is_video(f)?;
    super::on_demand::read_clip(doc, part, slide, f)
}

pub(super) fn clip_of_inner(pkg: Option<&Package>, part: Option<&str>, slide: &Slide, f: &Frame) -> Option<Clip> {
    let video = is_video(f)?;
    let ids: Vec<&str> = files(f).filter_map(|e| rel_attr(e, clip_attr(e)?.1)).collect();
    let related = |id: &&str| match office_core::formats::common::from_media_ref(id) {
        Some(media) => Some(media.to_string()),
        None => draw::related(pkg?, part?, id).filter(|part| pkg.is_some_and(|p| p.has(part))),
    };
    let media = ids.iter().find_map(related);
    let outside = |id: &&str| Some(pkg?.rels_shared(part?).ok()?.get(id).filter(|r| r.external)?.target.clone());
    let link = if media.is_none() { ids.iter().find_map(outside) } else { None };
    let trim = files(f).find_map(|e| e.child(P14, "trim")).map(|t| {
        let cut = |name: &str| t.attr(name).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);
        [cut("st"), cut("end")]
    });
    Some(Clip { video, media, link, trim, playing: timing::playing(slide, f.id) })
}

fn each<'a, F: FnMut(&'a Frame)>(frames: &'a [Frame], f: &mut F) {
    for frame in frames {
        f(frame);
        if let FrameContent::Group { frames } = &frame.content {
            each(frames, f);
        }
    }
}

/// The media the videos and sounds of a frame are, where it names them itself.
pub(super) fn media_in(f: &Frame) -> Vec<String> {
    let mut out = Vec::new();
    each(std::slice::from_ref(f), &mut |f| {
        let named = files(f).filter_map(|e| office_core::formats::common::from_media_ref(rel_attr(e, clip_attr(e)?.1)?));
        out.extend(named.map(str::to_string));
    });
    out
}

/// How the videos and sounds of `copies` of a slide's frames play there, by the ids the copies have. `given` has the
/// ones they had, when those are others.
pub(super) fn playing_in(slide: &Slide, copies: &[Frame], given: &[(u32, u32)]) -> Vec<(u32, Playing)> {
    if !copies.iter().any(has_clip) {
        return Vec::new();
    }
    super::on_demand::read_clips_playing(slide, copies, given)
}

pub(super) fn playing_in_inner(slide: &Slide, copies: &[Frame], given: &[(u32, u32)]) -> Vec<(u32, Playing)> {
    let mut out = Vec::new();
    each(copies, &mut |f| {
        if is_video(f).is_some() {
            let old = given.iter().find(|g| g.1 == f.id).map_or(f.id, |g| g.0);
            out.push((f.id, timing::playing(slide, old)));
        }
    });
    out
}

/// Has new videos and sounds on a slide play so.
pub(super) fn add_to(slide: &mut Slide, clips: &[(u32, Playing)]) {
    if clips.is_empty() {
        return;
    }
    super::on_demand::edit_clips_add(slide, clips);
}

pub(super) fn add_to_inner(slide: &mut Slide, clips: &[(u32, Playing)]) {
    for (id, how) in clips {
        if let Some(video) = super::find_frame(&slide.frames, *id).and_then(is_video) {
            timing::add_clip(slide, *id, video, *how);
        }
    }
}

fn markup(video: bool, media: &str) -> Element {
    let r = |el: Element, name: &str| el.with_attr(ns::R, name, media_ref(media));
    let click = Element::new(ns::A, "hlinkClick").with_attr(ns::R, "id", "").with_attr("", "action", "ppaction://media");
    let locks = Element::new(ns::A, "picLocks").with_attr("", "noChangeAspect", "1");
    let mut kept = r(Element::new(P14, "media"), "embed");
    kept.declare(Some("p14"), P14);
    let kept = Element::new(ns::P, "ext").with_attr("", "uri", MEDIA_EXT).with_child(kept);
    let file = r(Element::new(ns::A, if video { "videoFile" } else { "audioFile" }), "link");
    let nv = Element::new(ns::P, "nvPicPr")
        .with_child(Element::new(ns::P, "cNvPr").with_child(click))
        .with_child(Element::new(ns::P, "cNvPicPr").with_child(locks))
        .with_child(Element::new(ns::P, "nvPr").with_child(file).with_child(Element::new(ns::P, "extLst").with_child(kept)));
    let stretch = Element::new(ns::A, "stretch").with_child(Element::new(ns::A, "fillRect"));
    Element::new(ns::P, "pic")
        .with_child(nv)
        .with_child(Element::new(ns::P, "blipFill").with_child(Element::new(ns::A, "blip")).with_child(stretch))
        .with_child(Element::new(ns::P, "spPr"))
}

impl SlidesView {
    /// Puts a video or sound in the middle of the slide. It plays with the next click, as in PowerPoint.
    pub fn insert_clip(&mut self, new: &NewClip) -> Option<u32> {
        if self.doc.media(&new.media).is_none() || self.doc.media(&new.poster).is_none() {
            return None;
        }
        let (w, h) = self.size();
        let k = (w * 0.6 / new.width.max(1.0)).min(h * 0.6 / new.height.max(1.0)).min(1.0);
        let (bw, bh) = (new.width.max(1.0) * k, new.height.max(1.0) * k);
        let xf = Xfrm { x: px_emu((w - bw) / 2.0), y: px_emu((h - bh) / 2.0), width: px_emu(bw), height: px_emu(bh), ..Default::default() };
        let props = ShapeProps { xfrm: Some(xf.clone()), preset: Some("rect".into()), ..Default::default() };
        let mut f = new_frame(new.name.clone(), None, props, picture_content(new.poster.clone(), &xf));
        f.origin = Origin::new(markup(new.video, &new.media));
        self.begin_group();
        let id = self.insert_frame(f);
        let how = Playing { length: new.length.clamp(0.0, u32::MAX as f64) as u32, ..Default::default() };
        // A layout has no animations.
        if self.sel.active < super::DESIGNS {
            self.change_slide(self.sel.active, None, |s| timing::add_clip(s, id, new.video, how));
        }
        self.end_group();
        Some(id)
    }

    /// Changes how a video or sound plays.
    pub fn play_clip(&mut self, id: u32, how: Playing) -> bool {
        let video = self.shown().and_then(|s| super::find_frame(&s.frames, id)).and_then(is_video);
        let Some(video) = video.filter(|_| self.sel.active < super::DESIGNS) else { return false };
        self.change_slide(self.sel.active, None, |s| timing::play(s, id, video, how));
        true
    }

    /// Gives a video another poster: the media id of a picture.
    pub fn set_poster(&mut self, id: u32, poster: &str) -> bool {
        if self.doc.media(poster).is_none() || self.shown().and_then(|s| super::find_frame(&s.frames, id)).and_then(is_video).is_none() {
            return false;
        }
        self.change_slide(self.sel.active, None, |s| {
            let Some(f) = find_frame_mut(&mut s.frames, id) else { return };
            if let FrameContent::Picture { image } = &mut f.content {
                image.media = poster.to_string();
            }
            // How the old one was cut to the box, and recolored, was for that one.
            if let Some(mut el) = f.origin.get().cloned() {
                if let Some(fill) = el.child_mut(ns::P, "blipFill") {
                    fill.remove_children(ns::A, "srcRect");
                    if let Some(blip) = fill.child_mut(ns::A, "blip") {
                        blip.children.clear();
                    }
                }
                f.origin = Origin::new(el);
            }
        });
        true
    }
}

#[cfg(test)]
#[path = "clips_tests.rs"]
mod tests;
