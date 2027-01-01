//! Squarified treemaps (Bruls, Huizing & van Wijk). The index already
//! orders siblings by size. Only read a bounded prefix of each directory.
use crate::index::{Id, Index};

#[derive(Clone, Copy, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    fn inset(self, gap: f32) -> Self {
        Self {
            x: self.x + gap,
            y: self.y + gap,
            w: self.w - 2. * gap,
            h: self.h - 2. * gap,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Tile {
    pub bounds: Rect,
    // For a group, this is the first item to reveal, never a selection.
    pub id: Id,
    pub bytes: u64,
    pub rank: usize,
    pub grouped: usize,
    pub nested: bool,
    pub frame: bool,
    pub branch: usize,
}

pub const HEADER: f32 = 32.;

fn siblings(index: &Index, parent: Id, area: Rect, branch: Option<usize>) -> Vec<Tile> {
    let total = index.node(parent).bytes;
    if total == 0 || area.w <= 0. || area.h <= 0. {
        return vec![];
    }
    let ids = index.children(parent);
    let mut tiles = Vec::new();
    let mut remaining = total;
    let limit = if branch.is_some() { 24 } else { 96 };
    let scale = f64::from(area.w * area.h) / total as f64;
    for (rank, &id) in ids.iter().enumerate() {
        if remaining == 0 {
            break;
        }
        let size = index.node(id).bytes;
        let group = remaining > size && (rank >= limit || size as f64 * scale < 550.);
        let bytes = if group { remaining } else { size };
        tiles.push(Tile {
            bounds: Rect::default(),
            id,
            bytes,
            rank,
            grouped: if group { ids.len() - rank } else { 0 },
            nested: branch.is_some(),
            frame: false,
            branch: branch.unwrap_or(rank),
        });
        remaining -= bytes;
    }
    // The combined tail can be larger than the first sibling.
    if tiles.last().is_some_and(|tile| tile.grouped > 0) {
        tiles.sort_by_key(|t| std::cmp::Reverse(t.bytes));
    }
    squarify(&mut tiles, area);
    tiles
}

fn squarify(mut tiles: &mut [Tile], mut rect: Rect) {
    let mut remaining = tiles.iter().map(|t| t.bytes as f64).sum::<f64>();
    while let Some(first) = tiles.first() {
        let vertical = rect.w >= rect.h;
        let short = rect.w.min(rect.h);
        let long = rect.w.max(rect.h);
        // Compare the worst aspect ratio in this strip before adding a tile.
        let factor = remaining * f64::from(short) / f64::from(long);
        let mut best = f64::INFINITY;
        let mut sum = 0.;
        let mut len = 0;
        for tile in tiles.iter() {
            let small = tile.bytes as f64;
            let next = sum + small;
            let ratio = next * next / factor;
            let worst = (first.bytes as f64 / ratio).max(ratio / small);
            if worst > best {
                break;
            }
            best = worst;
            sum = next;
            len += 1;
        }
        let (strip, rest) = tiles.split_at_mut(len);
        let thickness = if rest.is_empty() {
            long
        } else {
            long * (sum / remaining) as f32
        };
        let mut offset = 0.;
        for (i, tile) in strip.iter_mut().enumerate() {
            let span = if i + 1 == len {
                short - offset
            } else {
                short * (tile.bytes as f64 / sum) as f32
            };
            tile.bounds = if vertical {
                Rect {
                    x: rect.x,
                    y: rect.y + offset,
                    w: thickness,
                    h: span,
                }
            } else {
                Rect {
                    x: rect.x + offset,
                    y: rect.y,
                    w: span,
                    h: thickness,
                }
            };
            offset += span;
        }
        if vertical {
            rect.x += thickness;
            rect.w -= thickness;
        } else {
            rect.y += thickness;
            rect.h -= thickness;
        }
        remaining -= sum;
        tiles = rest;
        if rect.w <= 0. || rect.h <= 0. {
            break;
        }
    }
}

pub fn layout(index: &Index, parent: Id, width: f32, height: f32) -> Vec<Tile> {
    let mut result = Vec::new();
    let area = Rect {
        w: width,
        h: height,
        ..Rect::default()
    };
    for mut tile in siblings(index, parent, area, None) {
        let r = tile.bounds.inset(2.);
        if r.w < 3. || r.h < 3. {
            continue;
        }
        tile.bounds = r;
        tile.frame = tile.grouped == 0 && index.node(tile.id).dir && r.w >= 170. && r.h >= 105.;
        result.push(tile);
        if tile.frame {
            let inside = Rect {
                x: r.x + 4.,
                y: r.y + HEADER,
                w: r.w - 8.,
                h: r.h - HEADER - 4.,
            };
            for mut child in siblings(index, tile.id, inside, Some(tile.rank)) {
                child.bounds = child.bounds.inset(1.5);
                if child.bounds.w >= 3. && child.bounds.h >= 3. {
                    result.push(child);
                }
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_fill_the_viewport_without_overlap_and_preserve_size_ratios() {
        let mut index = Index::new("test".into());
        for size in [190, 180, 130, 85, 50, 44, 25, 25, 18, 3, 0] {
            index.add(0, "file", false, size);
        }
        index.finish();
        for (w, h) in [(800., 500.), (500., 800.), (2000., 300.), (350., 220.)] {
            let rect = Rect {
                w,
                h,
                ..Rect::default()
            };
            let tiles = siblings(&index, 0, rect, None);
            let total = index.node(0).bytes;
            assert_eq!(tiles.iter().map(|t| t.bytes).sum::<u64>(), total);
            for (i, t) in tiles.iter().enumerate() {
                let r = t.bounds;
                assert!(t.bytes > 0 && r.w > 0. && r.h > 0.);
                assert!(r.x >= 0. && r.y >= 0. && r.x + r.w <= w + 0.01 && r.y + r.h <= h + 0.01);
                let share = r.w * r.h / (w * h);
                assert!((share - t.bytes as f32 / total as f32).abs() < 1e-5);
                for other in &tiles[..i] {
                    let b = other.bounds;
                    assert!(
                        r.x + r.w <= b.x + 0.01
                            || b.x + b.w <= r.x + 0.01
                            || r.y + r.h <= b.y + 0.01
                            || b.y + b.h <= r.y + 0.01
                    );
                }
            }
        }
    }

    #[test]
    fn four_equal_items_make_a_two_by_two_grid() {
        let mut index = Index::new("test".into());
        for _ in 0..4 {
            index.add(0, "x", false, 12);
        }
        index.finish();
        let tiles = layout(&index, 0, 400., 400.);
        assert_eq!(tiles.len(), 4);
        assert!(
            tiles
                .iter()
                .all(|t| t.bounds.w == 196. && t.bounds.h == 196.)
        );
    }

    #[test]
    fn large_folders_show_children_below_the_header_and_update_after_detach() {
        let mut index = Index::new("test".into());
        let folder = index.add(0, "folder", true, 0);
        let empty = index.add(0, "empty", true, 0);
        let file = index.add(folder, "x", false, 100);
        index.finish();
        assert!(layout(&index, empty, 600., 400.).is_empty());
        let tiles = layout(&index, 0, 600., 400.);
        assert_eq!(tiles.len(), 2);
        assert!(tiles[0].frame && tiles[1].nested);
        assert_eq!(tiles[1].id, file);
        assert!(tiles[1].bounds.y >= tiles[0].bounds.y + HEADER);
        assert_eq!(layout(&index, folder, 600., 400.)[0].id, file);
        index.detach(file);
        assert!(layout(&index, 0, 600., 400.).is_empty());
    }

    #[test]
    fn aggregate_tail_is_bounded_and_includes_all_remaining_bytes() {
        let mut index = Index::new("test".into());
        index.add(0, "big", false, 10000);
        for _ in 0..20000 {
            index.add(0, "tiny", false, 1);
        }
        index.finish();
        let tiles = layout(&index, 0, 800., 600.);
        assert_eq!(tiles.len(), 2);
        let tail = tiles.iter().find(|t| t.grouped != 0).unwrap();
        assert_eq!(tail.grouped, 20000);
        assert_eq!(tail.bytes, 20000);
        assert_eq!(tail.id, index.children(0)[1]);
    }
}
