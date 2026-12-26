//! A call's arguments as functions want them: numbers, texts, arrays and the rest.

use crate::eval::{self, Bound, Context, R, V};
use crate::formula::{Expr, Reference};

pub(crate) type Grid = Vec<Vec<V>>;

pub(crate) struct Args<'e, 'c, 'b> {
    pub list: &'e [Expr],
    pub cx: &'c mut Context<'b>,
}

impl Args<'_, '_, '_> {
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// Whether the argument at `i` is there, and something is between its commas.
    pub fn has(&self, i: usize) -> bool {
        self.list.get(i).is_some_and(|a| !matches!(a, Expr::Missing))
    }

    /// One value. An error in a cell is a value too, which what reads it gives back.
    pub fn value(&mut self, i: usize) -> R {
        match self.list.get(i) {
            Some(a) if self.cx.array => eval::eval_inner(a, self.cx).map(eval::scalar),
            Some(a) => eval::single(a, self.cx),
            None => Ok(V::Empty),
        }
    }

    pub fn num(&mut self, i: usize) -> Result<f64, &'static str> {
        eval::num(&self.value(i)?)
    }

    pub fn num_or(&mut self, i: usize, default: f64) -> Result<f64, &'static str> {
        if self.has(i) {
            self.num(i)
        } else {
            Ok(default)
        }
    }

    /// A number, or `None` if it was left out.
    pub fn maybe(&mut self, i: usize) -> Result<Option<f64>, &'static str> {
        self.has(i).then(|| self.num(i)).transpose()
    }

    pub fn text(&mut self, i: usize) -> Result<String, &'static str> {
        eval::text(&self.value(i)?)
    }

    pub fn truth_or(&mut self, i: usize, default: bool) -> Result<bool, &'static str> {
        if self.has(i) {
            eval::truthy(&self.value(i)?)
        } else {
            Ok(default)
        }
    }

    /// A day's serial number, from a number or a text that reads as a date.
    pub fn date(&mut self, i: usize) -> Result<f64, &'static str> {
        use eval::Book;
        let system = self.cx.date_system();
        Ok(eval::date_arg(&self.value(i)?, system)?.floor())
    }

    /// Rows of values, whose operators work on whole arrays. An error in one of them stays there.
    pub fn grid(&mut self, i: usize) -> Result<Grid, &'static str> {
        let a = self.list.get(i).ok_or("#VALUE!")?;
        eval::in_arrays(self.cx, |cx| eval::grid(a, cx))
    }

    /// [`Self::grid`] in one list, row by row.
    pub fn values(&mut self, i: usize) -> Result<Vec<V>, &'static str> {
        Ok(self.grid(i)?.into_iter().flatten().collect())
    }

    /// Every number in the arguments from `from` on, as SUM takes them.
    pub fn numbers(&mut self, from: usize) -> Result<Vec<f64>, &'static str> {
        eval::numbers(self.list.get(from..).unwrap_or_default(), self.cx)
    }

    /// The numbers of one argument.
    pub fn numbers_at(&mut self, i: usize) -> Result<Vec<f64>, &'static str> {
        eval::numbers(self.list.get(i..=i).unwrap_or_default(), self.cx)
    }

    /// [`Self::numbers_at`] of an argument that's a whole array even in a plain formula.
    pub fn whole_numbers(&mut self, i: usize) -> Result<Vec<f64>, &'static str> {
        let one = self.list.get(i..=i).unwrap_or_default();
        eval::in_arrays(self.cx, |cx| eval::numbers(one, cx))
    }

    /// The numbers two arguments of one size both have, side by side.
    pub fn pairs(&mut self, i: usize, j: usize) -> Result<(Vec<f64>, Vec<f64>), &'static str> {
        let (a, b) = (&self.list[i], &self.list[j]);
        eval::in_arrays(self.cx, |cx| eval::paired(a, b, cx))
    }

    pub fn is_reference(&mut self, i: usize) -> bool {
        self.list.get(i).is_some_and(|a| eval::refers(a, self.cx))
    }

    /// The cells an argument is, not what's in them. #VALUE! for anything else.
    pub fn references(&mut self, i: usize) -> Result<Vec<Reference>, &'static str> {
        eval::references(self.list.get(i).ok_or("#VALUE!")?, self.cx)
    }

    /// A LAMBDA, or a function by its name.
    pub fn function(&mut self, i: usize) -> R {
        match eval::eval_inner(self.list.get(i).ok_or("#VALUE!")?, self.cx)? {
            f @ V::Lambda(_) => Ok(f),
            V::Err(e) => Err(e),
            _ => Err("#VALUE!"),
        }
    }

    pub fn apply(&mut self, function: &V, args: Vec<Bound>) -> R {
        eval::apply_lambda(function, args, self.cx)
    }
}

/// How many rows and columns there are.
pub(crate) fn size(g: &Grid) -> (usize, usize) {
    (g.len(), g.first().map_or(0, Vec::len))
}

/// Numbers in rows, as an array or the one there is.
pub(crate) fn numbers_out(rows: Vec<Vec<f64>>) -> V {
    let each = |n: f64| if n.is_finite() { V::Num(n) } else { V::Err("#NUM!") };
    eval::shaped(rows.into_iter().map(|r| r.into_iter().map(each).collect()).collect())
}
