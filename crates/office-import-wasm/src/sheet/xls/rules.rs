use super::super::book::*;
use super::biff::{Rec, Recs};
use super::Globals;
pub struct Rules;
impl Rules {
    pub fn new(_: Option<Area>) -> Rules {
        Rules
    }
    pub fn record(&mut self, _: &Globals, _: Rec, _: &mut Recs, _: &mut Sheet, _: &mut Book) {}
    pub fn finish(self, _: &mut Sheet) {}
}
