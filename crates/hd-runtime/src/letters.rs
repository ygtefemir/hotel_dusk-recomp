//! Makes the letters of the game smooth in any size.
//!
//! The font has one bit for each pixel, and its lines are one pixel wide. So a
//! letter is drawn again as with a pen: lines go from pixel to pixel, and their
//! corners are rounded. The game shows letters as objects of 16x16 pixels, one
//! or two letters in each. The new shape is made from the pixels of the object,
//! so it works for every letter and language, and nothing has to be known about
//! the font or the code that writes.

use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The pixels of an object: a bit for each x in each row.
pub type Shape = [u16; SIZE];
pub const SIZE : usize = 16;

/// How many shapes are kept. A page of text needs about 100.
pub const SLOTS : usize = 512;
/// The distances are measured at so many places along a pixel.
pub const DETAIL : usize = 8;
/// A shape has so many of them along each side.
pub const CELL : usize = SIZE * DETAIL;

/// The shapes that the window can draw.
#[derive(Default)]
pub struct Letters {
    slots : HashMap<Shape, usize>,
    /// The shape in each slot, and when it was needed last.
    kept : Vec<(Shape, u32)>,
    count : u32,
    /// The slots that the graphics card does not have yet, with their distances.
    pub changed : Vec<(usize, Vec<u8>)>,
    /// The slots that had another shape before.
    pub reused : Vec<usize>,
}

impl Letters {
    /// The slot of a shape. The one that was not needed for the longest time is
    /// given to a new one.
    pub fn slot(&mut self, shape : &Shape) -> usize {
        self.count += 1;
        let slot = self.slots.get(shape).copied().unwrap_or_else(|| self.add(shape));
        self.kept[slot].1 = self.count;
        slot
    }

    fn add(&mut self, shape : &Shape) -> usize {
        let slot = if self.kept.len() < SLOTS {
            self.kept.push((*shape, 0));
            self.kept.len() - 1
        } else {
            let oldest = (0..SLOTS).min_by_key(|slot| self.kept[*slot].1).unwrap();
            self.slots.remove(&self.kept[oldest].0);
            self.kept[oldest].0 = *shape;
            self.reused.push(oldest);
            oldest
        };
        self.slots.insert(*shape, slot);
        self.changed.retain(|(changed, _)| *changed != slot);
        self.changed.push((slot, distances(shape)));
        slot
    }
}

/// Whether this can be a letter: it has pixels, but no area that is filled.
pub fn is_letter(shape : &Shape) -> bool {
    let filled = |rows : &[u16]| rows.iter().fold(!0, |all, row| all & row & row << 1 & row << 2) != 0;
    shape.iter().any(|row| *row != 0) && !shape.windows(3).any(filled)
}

/// x and y of a pixel.
type Place = (i32, i32);
type Point = [f32; 2];
type Edge = (Place, Place);

fn edge(a : Place, b : Place) -> Edge {
    (a.min(b), a.max(b))
}

/// How far each place is from the line of the pen, from 255 for a whole pixel
/// inside to 0 for a whole pixel outside.
fn distances(shape : &Shape) -> Vec<u8> {
    // Half of the width of the pen
    const PEN : f32 = 0.5;
    let mut result = vec![f32::MAX; CELL * CELL];
    // `reach` is what lies around a line or square and still has to be measured
    let mut measure = |from : Point, to : Point, distance : &dyn Fn(Point) -> f32| {
        let reach = PEN + 1.0;
        let range = |n : usize| {
            let start = (from[n].min(to[n]) + 0.5 - reach) * DETAIL as f32;
            let end = (from[n].max(to[n]) + 0.5 + reach) * DETAIL as f32;
            start.max(0.0) as usize..(end.max(0.0) as usize).min(CELL)
        };
        for y in range(1) {
            for x in range(0) {
                let at = [x, y].map(|n| (n as f32 + 0.5) / DETAIL as f32 - 0.5);
                let result = &mut result[y * CELL + x];
                *result = result.min(distance(at));
            }
        }
    };
    let (lines, squares) = lines(shape);
    for line in lines.iter().map(|line| rounded(&straightened(line))) {
        for ends in line.windows(2) {
            let [a, b] = [ends[0], ends[1]];
            let way = [b[0] - a[0], b[1] - a[1]];
            let square = (way[0] * way[0] + way[1] * way[1]).max(1e-9);
            measure(a, b, &|at| {
                let part = (((at[0] - a[0]) * way[0] + (at[1] - a[1]) * way[1]) / square).clamp(0.0, 1.0);
                (at[0] - a[0] - part * way[0]).hypot(at[1] - a[1] - part * way[1])
            });
        }
    }
    for (x, y) in squares {
        let from = [x as f32, y as f32];
        let outside = |at : Point, n : usize| (at[n] - from[n] - 0.5).abs() - 0.5;
        measure(from, from.map(|c| c + 1.0), &|at| outside(at, 0).max(0.0).hypot(outside(at, 1).max(0.0)));
    }
    result.into_iter().map(|distance| ((1.0 + PEN - distance).clamp(0.0, 2.0) * 127.5).round() as u8).collect()
}

/// The lines from pixel to pixel, and the upper left corners of squares of 2x2
/// pixels that are filled.
fn lines(shape : &Shape) -> (Vec<Vec<Place>>, BTreeSet<Place>) {
    let places = (0..SIZE as i32).flat_map(|y| (0..SIZE as i32).map(move |x| (x, y)));
    let set : BTreeSet<Place> = places.filter(|(x, y)| shape[*y as usize] >> x & 1 == 1).collect();
    let (missing, squares) = side_by_side(&set);
    let mut next : BTreeMap<Place, Vec<Place>> = set.iter().map(|place| (*place, Vec::new())).collect();
    for &(x, y) in &set {
        let beside = [(x + 1, y), (x, y + 1)].into_iter().filter(|other| !missing.contains(&edge((x, y), *other)));
        // Pixels that only touch at a corner, unless there is a way around it
        let slanted = [1, -1].into_iter().filter(|side| !set.contains(&(x + side, y)) && !set.contains(&(x, y + 1)));
        let others : Vec<_> = beside.chain(slanted.map(|side| (x + side, y + 1))).filter(|other| set.contains(other)).collect();
        for other in others {
            next.get_mut(&(x, y)).unwrap().push(other);
            next.get_mut(&other).unwrap().push((x, y));
        }
    }
    let mut done = BTreeSet::new();
    let mut lines = Vec::new();
    // Each line goes on up to an end or a branch. What is left are rings
    let (inner, ends) : (Vec<Place>, Vec<Place>) = set.iter().partition(|place| next[place].len() == 2);
    for start in ends.into_iter().chain(inner) {
        if next[&start].is_empty() {
            lines.push(vec![start; 2]);
        }
        for &second in &next[&start] {
            if !done.insert(edge(start, second)) {
                continue;
            }
            let mut line = vec![start, second];
            let mut last = second;
            while next[&last].len() == 2 && let Some(&place) = next[&last].iter().find(|place| !done.contains(&edge(last, **place))) {
                done.insert(edge(last, place));
                line.push(place);
                last = place;
            }
            lines.push(line);
        }
    }
    (lines, squares)
}

/// Where two lines lie side by side. In an N a slanted line begins beside the
/// upright one: it joins that at its far end, so the other ways from one to the
/// other are left out. Everything else is filled: the squares.
fn side_by_side(set : &BTreeSet<Place>) -> (BTreeSet<Edge>, BTreeSet<Place>) {
    let (mut missing, mut filled, mut joined) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for turned in [false, true] {
        // The two lines go down; `turned` is for those that go to the right
        let place = |x : i32, y : i32| if turned { (y, x) } else { (x, y) };
        let has = |x : i32, y : i32| set.contains(&place(x, y));
        let both = |x : i32, y : i32| has(x, y) && has(x + 1, y);
        for &(a, b) in set {
            let (x, top) = place(a, b);
            if !both(x, top) || !both(x, top + 1) || both(x, top - 1) {
                continue;
            }
            let bottom = (top..).find(|y| !both(x, y + 1)).unwrap();
            let ends = |x : i32| !has(x, top - 1) && !has(x, bottom + 1);
            let join = match (ends(x), ends(x + 1)) {
                (true, true) | (false, false) => None,
                (left, _) => {
                    // The side on which the slanted line goes away
                    let side = if left { x - 1 } else { x + 2 };
                    let up = has(side, top - 1) || has(side, top);
                    let down = has(side, bottom + 1) || has(side, bottom);
                    (up != down).then_some(if up { bottom } else { top })
                }
            };
            let squares = (top..bottom).map(|y| place(x, y));
            match join {
                Some(join) => {
                    let ways = (top..=bottom).filter(|y| *y != join).map(|y| edge(place(x, y), place(x + 1, y)));
                    missing.extend(ways);
                    joined.extend(squares);
                }
                None => filled.extend(squares),
            }
        }
    }
    (missing, &filled - &joined)
}

/// A slanted line has steps: runs of about the same length, with a slanted way
/// from each to the next. Only the ends of such a line are left.
fn straightened(line : &[Place]) -> Vec<Place> {
    let ways : Vec<Place> = line.windows(2).map(|ends| (ends[1].0 - ends[0].0, ends[1].1 - ends[0].1)).collect();
    let mut result = vec![line[0]];
    let mut at = 0;
    while at < ways.len() {
        at = [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .into_iter()
            .flat_map(|run : Place| [1, -1].map(|side| (run, if run.0 == 0 { (side, run.1) } else { (run.0, side) })))
            .filter_map(|(run, step)| slanted_end(&ways, at, run, step))
            .max()
            .unwrap_or(at + 1);
        result.push(line[at]);
    }
    result
}

/// Where a slanted line that begins at `start` ends. `run` is the way along its
/// runs and `step` the one between them.
fn slanted_end(ways : &[Place], start : usize, run : Place, step : Place) -> Option<usize> {
    let mut end = start;
    let mut runs = vec![0];
    while let Some(way) = ways.get(end).filter(|way| **way == run || **way == step) {
        if *way == step {
            runs.push(0);
        } else {
            *runs.last_mut()? += 1;
        }
        end += 1;
    }
    let inner = runs.get(1..runs.len() - 1)?;
    let (least, most) = (*inner.iter().min()?, *inner.iter().max()?);
    // The first and the last run may be cut off, but a long one is another line
    if most == 0 || most - least > 1 || runs[0] > most + 1 {
        return None;
    }
    let last = *runs.last()?;
    if last > most + 1 {
        end -= last;
    }
    // A single run in the middle of a line is the bend of an s
    let is_bend = inner.len() == 1 && start > 0 && end < ways.len();
    (!is_bend && end - start >= 3).then_some(end)
}

/// Rounds the corners. The line then goes through the middle between every two
/// places, and the ends stay (Chaikin's way to cut corners).
fn rounded(line : &[Place]) -> Vec<Point> {
    let points : Vec<Point> = line.iter().map(|(x, y)| [*x as f32, *y as f32]).collect();
    if points.len() < 3 {
        return points;
    }
    let is_ring = line.first() == line.last();
    let between = |a : Point, b : Point, part : f32| [0, 1].map(|n| a[n] + (b[n] - a[n]) * part);
    let close = |inner : Vec<Point>| {
        let (first, last) = if is_ring { (None, inner[0]) } else { (Some(points[0]), points[points.len() - 1]) };
        first.into_iter().chain(inner).chain([last]).collect::<Vec<_>>()
    };
    let middles = close(points.windows(2).map(|ends| between(ends[0], ends[1], 0.5)).collect());
    (0..3).fold(middles, |line, _| close(line.windows(2).flat_map(|ends| [0.25, 0.75].map(|part| between(ends[0], ends[1], part))).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(rows : &str) -> Shape {
        let mut shape = [0; SIZE];
        for (row, line) in shape.iter_mut().zip(rows.split_whitespace()) {
            *row = line.chars().enumerate().map(|(x, c)| ((c == '#') as u16) << x).sum();
        }
        shape
    }

    /// Whether the pen was at this place, in pixels from the upper left corner.
    fn is_drawn(distances : &[u8], x : f32, y : f32) -> bool {
        distances[(y * DETAIL as f32) as usize * CELL + (x * DETAIL as f32) as usize] > 127
    }

    /// Every pixel of a letter is still there in the middle, and nothing is
    /// drawn where there is no pixel near.
    #[test]
    fn keeps_the_letter() {
        for rows in ["#...# ##..# ##..# #.#.# #.#.# #..## #..##", ".###. #.... .##.. ...#. ###..", "#", "##### #...# #...# #####"] {
            let shape = shape(rows);
            let distances = distances(&shape);
            let has = |x : i32, y : i32| (0..16).contains(&x) && (0..16).contains(&y) && shape[y as usize] >> x & 1 == 1;
            for (x, y) in (0..16).flat_map(|y| (0..16).map(move |x| (x, y))) {
                let near = (-1..=1).any(|a| (-1..=1).any(|b| has(x + a, y + b)));
                let drawn = [0.2, 0.35, 0.5, 0.65, 0.8].iter().any(|a| [0.2, 0.35, 0.5, 0.65, 0.8].iter().any(|b| is_drawn(&distances, x as f32 + a, y as f32 + b)));
                assert!(drawn || !has(x, y), "{rows}: {x} {y} is missing");
                assert!(near || !drawn, "{rows}: {x} {y} is too much");
            }
        }
    }

    /// The steps of a slanted line are gone, a corner is round, and the bend of
    /// an s is not a straight line.
    #[test]
    fn slanted_lines() {
        assert_eq!(straightened(&[(0, 0), (0, 1), (1, 2), (1, 3), (2, 4), (2, 5)]), [(0, 0), (2, 5)]);
        assert_eq!(straightened(&[(0, 0), (0, 1), (0, 2), (0, 3), (1, 4)]).len(), 5);
        let bend = [(3, 0), (2, 0), (1, 0), (0, 1), (1, 2), (2, 2), (3, 3), (2, 4), (1, 4), (0, 4)];
        assert_eq!(straightened(&bend), bend);
        let corner = distances(&shape("#### #... #... #..."));
        assert!(!is_drawn(&corner, 0.1, 0.1) && is_drawn(&corner, 0.5, 2.5) && is_drawn(&corner, 2.5, 0.5));
    }

    /// In an N the slanted line leaves the upright one only once: the place
    /// between them is not filled.
    #[test]
    fn joins_once() {
        let (missing, squares) = side_by_side(&(0..5).map(|y| (0, y)).chain([(1, 1), (1, 2), (2, 3), (2, 4)]).collect());
        assert_eq!((missing.into_iter().collect::<Vec<_>>(), squares.len()), (vec![((0, 2), (1, 2))], 0));
        assert_eq!(lines(&shape("## ##")).1.len(), 1);
    }

    #[test]
    fn what_is_a_letter() {
        assert!(is_letter(&shape("##### #...# ##..#")) && is_letter(&shape("######## ########")));
        assert!(!is_letter(&shape("")) && !is_letter(&shape(". .### .### .###")));
    }

    /// A shape keeps its slot as long as it is needed.
    #[test]
    fn slots() {
        let mut letters = Letters::default();
        let numbered = |n : usize| std::array::from_fn(|row| if row == 0 { n as u16 + 1 } else { 0 });
        for n in 0..SLOTS {
            assert_eq!(letters.slot(&numbered(n)), n);
        }
        assert_eq!((letters.slot(&numbered(0)), letters.changed.len()), (0, SLOTS));
        assert_eq!((letters.slot(&numbered(SLOTS)), letters.slot(&numbered(0))), (1, 0));
        assert_eq!((letters.changed.len(), letters.changed.last().unwrap().0), (SLOTS, 1));
        assert_eq!(letters.reused, [1]);
    }
}
