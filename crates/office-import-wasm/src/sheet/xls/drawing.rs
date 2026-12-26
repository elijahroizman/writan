use super::super::book::*;
use super::biff::{Rec, Recs};
use super::Globals;
use office_legacy::picture::Store;
#[derive(Default)]
pub struct Drawn;
impl Drawn {
    pub fn chart(&mut self, _: usize) {}
    pub fn record(&mut self, _: &Globals, _: Rec, _: &mut Recs, _: &mut Sheet, _: &mut Book) {}
    pub fn finish(self, _: &Globals, _: &mut Sheet, _: &mut Book, _: &mut Parts, _: &mut Store) {}
}
pub fn chart_sheet(_: &mut Sheet, _: (), _: &mut Parts) {}
