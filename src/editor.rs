//! The editing state of an open document, free of any UI code.

use std::collections::{BTreeMap, BTreeSet};

use crate::geometry::{Area, Corner, Point};
use crate::page_group::PageGroup;
use crate::ratio::Ratio;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Draw,
    Select,
}

/// What the main panel shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Stacked,
    /// A zero-based page index.
    Page(usize),
}

/// The edges or center lines that areas are to have in common.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    None,
    /// Drawing or resizing; the anchor is the corner that stays put.
    Resize { anchor: Point },
    /// Moving; `grab` is where the pointer took hold and `start` the area at that time.
    Move { grab: Point, start: Area },
}

/// What the pointer would act on, used to choose a cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hover {
    Draw,
    Corner(Corner),
    Area,
    Nothing,
}

pub struct Editor {
    groups: Vec<PageGroup>,
    current: usize,
    /// The selected area or, if there are several, the one that the others are aligned with.
    selected: Option<usize>,
    /// Further selected areas; empty if `selected` is `None`.
    others: BTreeSet<usize>,
    mode: Mode,
    view: View,
    drag: Drag,
    /// Goes up whenever areas may have changed.
    revision: u64,
    /// What new and resized areas are held to.
    ratio: Option<Ratio>,
    /// The selected area before and after it was given the ratio.
    reshaped: Option<(Area, Area)>,
    width: i32,
    height: i32,
}

impl Editor {
    /// `groups` must not be empty. `width` and `height` are the size of the view.
    pub fn new(groups: Vec<PageGroup>, width: i32, height: i32) -> Self {
        let mut editor = Self {
            groups,
            current: 0,
            selected: None,
            others: BTreeSet::new(),
            mode: Mode::Draw,
            view: View::Stacked,
            drag: Drag::None,
            revision: 0,
            ratio: None,
            reshaped: None,
            width,
            height,
        };
        editor.select_group(0);
        editor
    }

    pub fn groups(&self) -> &[PageGroup] {
        &self.groups
    }

    pub fn current_group(&self) -> usize {
        self.current
    }

    pub fn group(&self) -> &PageGroup {
        &self.groups[self.current]
    }

    pub fn areas(&self) -> &[Area] {
        &self.group().areas
    }

    fn areas_mut(&mut self) -> &mut Vec<Area> {
        self.revision += 1;
        &mut self.groups[self.current].areas
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_dragging(&self) -> bool {
        self.drag != Drag::None
    }

    /// The areas of all groups that have any, by index of the group.
    pub fn all_areas(&self) -> BTreeMap<usize, Vec<Area>> {
        let groups = self.groups.iter().enumerate();
        groups.filter(|(_, g)| !g.areas.is_empty()).map(|(i, g)| (i, g.areas.clone())).collect()
    }

    /// Replaces the areas of all groups. Returns how many belong to groups that do not exist.
    pub fn set_all_areas(&mut self, areas: &BTreeMap<usize, Vec<Area>>) -> usize {
        self.revision += 1;
        self.select(None);
        self.drag = Drag::None;
        for (index, group) in self.groups.iter_mut().enumerate() {
            let areas = areas.get(&index).into_iter().flatten();
            group.areas = areas.map(|area| area.fitted(self.width, self.height)).collect();
        }
        self.mode = if self.areas().is_empty() { Mode::Draw } else { Mode::Select };
        areas.range(self.groups.len()..).map(|(_, areas)| areas.len()).sum()
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn selected_area(&self) -> Option<Area> {
        self.selected.map(|i| self.areas()[i])
    }

    pub fn is_selected(&self, index: usize) -> bool {
        self.selected == Some(index) || self.others.contains(&index)
    }

    pub fn selected_count(&self) -> usize {
        usize::from(self.selected.is_some()) + self.others.len()
    }

    /// Selects this area only, or none.
    fn select(&mut self, index: Option<usize>) {
        self.selected = index;
        self.others.clear();
    }

    /// Adds the area at `p` to the selection, or removes it from there.
    pub fn toggle_selected(&mut self, p: Point) {
        self.drag = Drag::None;
        let Some(index) = self.area_at(self.clamp(p)) else { return };
        if self.selected == Some(index) {
            self.selected = self.others.pop_first();
        } else if self.selected.is_none() {
            self.selected = Some(index);
        } else if !self.others.remove(&index) {
            self.others.insert(index);
        }
    }

    /// Sets the ratio for areas from now on, and for the selected one at once.
    pub fn set_ratio(&mut self, ratio: Option<Ratio>) {
        self.ratio = ratio;
        let (Some(ratio), Some(index)) = (ratio, self.selected) else { return };
        let area = self.areas()[index];
        // Trying one ratio after the other must not make the area ever larger.
        let original = match self.reshaped {
            Some((original, result)) if result == area => original,
            _ => area,
        };
        let (mut w, mut h) = ratio.covering(original.w, original.h);
        if w > self.width || h > self.height {
            (w, h) = ratio.within(self.width, self.height);
        }
        let x = original.x + (original.w - w) / 2;
        let y = original.y + (original.h - h) / 2;
        let result = Area::new(x, y, w, h).fitted(self.width, self.height);
        self.areas_mut()[index] = result;
        self.reshaped = Some((original, result));
    }

    /// The area between a corner that stays put and the pointer.
    fn resized(&self, anchor: Point, p: Point) -> Area {
        let p = self.clamp(p);
        let Some(ratio) = self.ratio else { return Area::spanning(anchor, p) };
        let to_left = p.x < anchor.x || (p.x == anchor.x && anchor.x == self.width);
        let to_top = p.y < anchor.y || (p.y == anchor.y && anchor.y == self.height);
        let space_x = if to_left { anchor.x } else { self.width - anchor.x };
        let space_y = if to_top { anchor.y } else { self.height - anchor.y };
        let (mut w, mut h) = ratio.covering((p.x - anchor.x).abs(), (p.y - anchor.y).abs());
        if w > space_x || h > space_y {
            (w, h) = ratio.within(space_x, space_y);
        }
        let x = if to_left { anchor.x - w } else { anchor.x };
        let y = if to_top { anchor.y - h } else { anchor.y };
        Area::new(x, y, w, h)
    }

    pub fn select_group(&mut self, index: usize) {
        self.current = index;
        self.select(None);
        self.drag = Drag::None;
        self.view = self.views()[0];
        self.mode = if self.areas().is_empty() { Mode::Draw } else { Mode::Select };
    }

    pub fn view(&self) -> View {
        self.view
    }

    /// Everything that can be shown for the current group, in order.
    pub fn views(&self) -> Vec<View> {
        let group = self.group();
        let stacked = group.is_stack().then_some(View::Stacked);
        stacked.into_iter().chain(group.pages.iter().map(|&p| View::Page(p))).collect()
    }

    pub fn set_view(&mut self, view: View) {
        if self.views().contains(&view) {
            self.view = view;
        }
    }

    /// Goes `offset` views forward or, if negative, backward; stops at either end.
    pub fn step_view(&mut self, offset: isize) {
        let views = self.views();
        let index = views.iter().position(|v| *v == self.view).unwrap_or(0);
        self.view = views[index.saturating_add_signed(offset).min(views.len() - 1)];
    }

    /// The page "save current selection" refers to: the visible one or, in the stacked view,
    /// the first of the group.
    pub fn current_page(&self) -> usize {
        match self.view {
            View::Page(page) => page,
            View::Stacked => self.group().pages[0],
        }
    }

    fn area_at(&self, p: Point) -> Option<usize> {
        self.areas().iter().rposition(|a| a.contains(p))
    }

    fn clamp(&self, p: Point) -> Point {
        Point { x: p.x.clamp(0, self.width), y: p.y.clamp(0, self.height) }
    }

    pub fn hover(&self, p: Point) -> Hover {
        if self.mode == Mode::Draw {
            Hover::Draw
        } else if let Some(corner) = self.selected_area().and_then(|a| a.corner_at(p)) {
            Hover::Corner(corner)
        } else if self.area_at(p).is_some() {
            Hover::Area
        } else {
            Hover::Nothing
        }
    }

    pub fn press(&mut self, p: Point) {
        let p = self.clamp(p);
        if self.mode == Mode::Draw {
            self.areas_mut().push(Area::spanning(p, p));
            self.select(Some(self.areas().len() - 1));
            self.drag = Drag::Resize { anchor: p };
            return;
        }
        if let Some(area) = self.selected_area()
            && let Some(corner) = area.corner_at(p)
        {
            self.others.clear();
            self.drag = Drag::Resize { anchor: area.anchor_opposite(corner) };
            return;
        }
        self.select(self.area_at(p));
        self.drag = match self.selected_area() {
            Some(start) => Drag::Move { grab: p, start },
            None => Drag::None,
        };
    }

    pub fn drag_to(&mut self, p: Point) {
        let Some(index) = self.selected else { return };
        let (width, height) = (self.width, self.height);
        let area = match self.drag {
            Drag::None => return,
            Drag::Resize { anchor } => self.resized(anchor, p),
            Drag::Move { grab, start } => {
                start.translated(p.x - grab.x, p.y - grab.y).fitted(width, height)
            }
        };
        self.areas_mut()[index] = area;
    }

    pub fn release(&mut self) {
        // Discard what is too small to be intended, such as the result of a mere click.
        if self.drag != Drag::None && self.selected_area().is_some_and(|a| a.w <= 0 || a.h <= 10) {
            self.delete_selected();
        }
        self.drag = Drag::None;
        self.mode = Mode::Select;
    }

    /// Moves or resizes the selected area; the result is kept within the page.
    pub fn set_selected_area(&mut self, area: Area) {
        if let Some(index) = self.selected {
            let mut area = Area { w: area.w.max(1), h: area.h.max(1), ..area };
            if let Some(ratio) = self.ratio {
                let previous = self.areas()[index];
                if area.w != previous.w {
                    area.h = ratio.height(area.w).max(1);
                } else if area.h != previous.h {
                    area.w = ratio.width(area.h).max(1);
                }
                if area.w > self.width || area.h > self.height {
                    (area.w, area.h) = ratio.within(self.width, self.height);
                }
            }
            self.areas_mut()[index] = area.fitted(self.width, self.height);
        }
    }

    pub fn delete_selected(&mut self) {
        self.drag = Drag::None;
        for index in (0..self.areas().len()).rev() {
            if self.is_selected(index) {
                self.areas_mut().remove(index);
            }
        }
        self.select(None);
    }

    pub fn delete_all(&mut self) {
        self.select(None);
        self.drag = Drag::None;
        self.areas_mut().clear();
    }

    /// Adds a copy of `area` and selects it.
    pub fn paste(&mut self, area: Area) {
        let (width, height) = (self.width, self.height);
        let mut area = area.fitted(width, height);
        // Keep a copy from hiding exactly behind the area it was made of.
        while self.areas().contains(&area) {
            let moved = area.translated(5, 5).fitted(width, height);
            if moved == area {
                break;
            }
            area = moved;
        }
        self.areas_mut().push(area);
        self.select(Some(self.areas().len() - 1));
        self.mode = Mode::Select;
    }

    fn replace_selected(&mut self, halves: impl FnOnce(Area) -> [Area; 2]) {
        if let Some(index) = self.selected {
            let area = self.areas()[index];
            let halves = halves(area);
            if halves.iter().all(|a| a.w > 0 && a.h > 0) {
                self.areas_mut().splice(index..=index, halves);
                self.select(None);
            }
        }
    }

    /// Splits the selected area into a left and a right half.
    pub fn split_horizontally(&mut self) {
        self.replace_selected(|a| {
            let left = a.w / 2;
            [Area { w: left, ..a }, Area { x: a.x + left, w: a.w - left, ..a }]
        });
    }

    /// Splits the selected area into an upper and a lower half.
    pub fn split_vertically(&mut self) {
        self.replace_selected(|a| {
            let upper = a.h / 2;
            [Area { h: upper, ..a }, Area { y: a.y + upper, h: a.h - upper, ..a }]
        });
    }

    /// The areas to be arranged: the selected ones if there are several, otherwise all of the
    /// group.
    fn arranged(&self) -> Vec<usize> {
        let is_all = self.others.is_empty();
        (0..self.areas().len()).filter(|&i| is_all || self.is_selected(i)).collect()
    }

    /// Replaces the areas to be arranged; the results are kept within the page.
    fn arrange(&mut self, change: impl Fn(Area) -> Area) {
        let (width, height) = (self.width, self.height);
        let indices = self.arranged();
        let areas = self.areas_mut();
        for index in indices {
            areas[index] = change(areas[index]).fitted(width, height);
        }
    }

    /// The width of the widest and the height of the tallest area to be arranged.
    fn largest_size(&self) -> (i32, i32) {
        let areas = self.arranged().into_iter().map(|i| self.areas()[i]);
        areas.fold((0, 0), |(w, h), area| (w.max(area.w), h.max(area.h)))
    }

    /// Gives the areas the width of the widest.
    pub fn equalize_widths(&mut self) {
        let (w, _) = self.largest_size();
        let ratio = self.ratio;
        self.arrange(|area| {
            // Areas that have the ratio keep it.
            let h = ratio.filter(|r| r.matches(area)).map_or(area.h, |r| r.height(w));
            Area { w, h, ..area }
        });
    }

    /// Gives the areas the height of the tallest.
    pub fn equalize_heights(&mut self) {
        let (_, h) = self.largest_size();
        let ratio = self.ratio;
        self.arrange(|area| {
            let w = ratio.filter(|r| r.matches(area)).map_or(area.w, |r| r.width(h));
            Area { w, h, ..area }
        });
    }

    /// Gives the areas the width of the widest and the height of the tallest.
    pub fn equalize_sizes(&mut self) {
        let (mut w, mut h) = self.largest_size();
        if let Some(ratio) = self.ratio
            && self.arranged().into_iter().any(|i| ratio.matches(self.areas()[i]))
        {
            (w, h) = ratio.covering(w, h);
            if w > self.width || h > self.height {
                (w, h) = ratio.within(self.width, self.height);
            }
        }
        self.arrange(|area| Area { w, h, ..area });
    }

    /// Moves the areas to line up with the selected one or, without a selection, with the
    /// outermost edges or the center of them all.
    pub fn align(&mut self, alignment: Alignment) {
        let areas = self.arranged().into_iter().map(|i| self.areas()[i]);
        let bounds = areas.reduce(|a, b| {
            let (x, y) = (a.x.min(b.x), a.y.min(b.y));
            Area::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y)
        });
        let Some(target) = self.selected_area().or(bounds) else { return };
        self.arrange(|area| match alignment {
            Alignment::Left => Area { x: target.x, ..area },
            Alignment::Center => Area { x: target.x + (target.w - area.w) / 2, ..area },
            Alignment::Right => Area { x: target.right() - area.w, ..area },
            Alignment::Top => Area { y: target.y, ..area },
            Alignment::Middle => Area { y: target.y + (target.h - area.h) / 2, ..area },
            Alignment::Bottom => Area { y: target.bottom() - area.h, ..area },
        });
    }

    /// The crop areas of every page, in page order.
    pub fn areas_by_page(&self) -> Vec<(usize, Vec<Area>)> {
        let mut pages: Vec<_> = self
            .groups
            .iter()
            .flat_map(|g| g.pages.iter().map(|&page| (page, g.areas.clone())))
            .collect();
        pages.sort_by_key(|(page, _)| *page);
        pages
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::pt;
    use crate::page_group::GroupType;

    fn editor(group_type: GroupType, pages: usize) -> Editor {
        Editor::new(PageGroup::create(group_type, pages), 600, 800)
    }

    fn draw(editor: &mut Editor, from: Point, to: Point) {
        editor.set_mode(Mode::Draw);
        editor.press(from);
        editor.drag_to(to);
        editor.release();
    }

    #[test]
    fn drawing_selects_the_new_area_and_leaves_draw_mode() {
        let mut e = editor(GroupType::All, 3);
        assert_eq!(e.mode(), Mode::Draw);
        // Dragging up and left, beyond the page.
        draw(&mut e, pt(100, 100), pt(-20, 30));
        assert_eq!(e.areas(), [Area::new(0, 30, 100, 70)]);
        assert_eq!(e.selected(), Some(0));
        assert_eq!(e.mode(), Mode::Select);
    }

    #[test]
    fn areas_are_held_to_the_ratio() {
        let mut e = editor(GroupType::All, 1);
        e.set_ratio(Some(Ratio::new(3, 4)));
        // The pointer is always within the area, in whatever direction it goes.
        draw(&mut e, pt(100, 100), pt(400, 200));
        assert_eq!(e.selected_area(), Some(Area::new(100, 100, 300, 400)));
        e.press(pt(100, 100));
        e.drag_to(pt(250, 300));
        e.release();
        assert_eq!(e.selected_area(), Some(Area::new(250, 300, 150, 200)));
        // The other side of the corner that stays put.
        e.press(pt(250, 300));
        e.drag_to(pt(430, 520));
        assert_eq!(e.selected_area(), Some(Area::new(400, 500, 30, 40)));
        // The page ends before the area reaches the pointer.
        e.drag_to(pt(600, 800));
        e.release();
        assert_eq!(e.selected_area(), Some(Area::new(400, 500, 200, 267)));

        // Whichever length is entered, the other one follows.
        e.set_selected_area(Area::new(400, 500, 90, 267));
        assert_eq!(e.selected_area(), Some(Area::new(400, 500, 90, 120)));
        e.set_selected_area(Area::new(400, 500, 90, 200));
        assert_eq!(e.selected_area(), Some(Area::new(400, 500, 150, 200)));
        e.set_selected_area(Area::new(10, 20, 150, 200));
        assert_eq!(e.selected_area(), Some(Area::new(10, 20, 150, 200)));
        e.set_ratio(Some(Ratio::new(4, 3)));
        assert_eq!(e.selected_area(), Some(Area::new(0, 20, 267, 200)));
        e.set_selected_area(Area::new(0, 0, 267, 800));
        assert_eq!(e.selected_area(), Some(Area::new(0, 0, 600, 450)));

        e.set_ratio(None);
        e.set_selected_area(Area::new(0, 0, 600, 100));
        assert_eq!(e.selected_area(), Some(Area::new(0, 0, 600, 100)));
    }

    #[test]
    fn drawing_from_the_edge_of_the_page_with_a_ratio() {
        let mut e = editor(GroupType::All, 1);
        e.set_ratio(Some(Ratio::new(1, 1)));
        draw(&mut e, pt(600, 800), pt(600, 700));
        assert_eq!(e.selected_area(), Some(Area::new(500, 700, 100, 100)));
        draw(&mut e, pt(300, 300), pt(300, 300));
        assert_eq!(e.areas().len(), 1);
    }

    #[test]
    fn a_ratio_applies_to_the_selected_area() {
        let mut e = editor(GroupType::All, 1);
        draw(&mut e, pt(200, 200), pt(300, 300));
        for _ in 0..3 {
            e.set_ratio(Some(Ratio::new(1, 2)));
            assert_eq!(e.selected_area(), Some(Area::new(200, 150, 100, 200)));
            e.set_ratio(Some(Ratio::new(2, 1)));
            assert_eq!(e.selected_area(), Some(Area::new(150, 200, 200, 100)));
        }
        e.set_ratio(None);
        draw(&mut e, pt(0, 0), pt(600, 800));
        e.set_ratio(Some(Ratio::new(1, 1)));
        assert_eq!(e.selected_area(), Some(Area::new(0, 100, 600, 600)));
        // All of the same width, and still squares.
        draw(&mut e, pt(0, 0), pt(100, 100));
        e.equalize_widths();
        assert_eq!(e.areas()[2], Area::new(0, 0, 600, 600));
        // The first one has another shape and hence keeps its height.
        assert_eq!(e.areas()[0], Area::new(0, 200, 600, 100));
    }

    #[test]
    fn replacing_all_areas() {
        let mut e = editor(GroupType::Individual, 3);
        draw(&mut e, pt(100, 100), pt(200, 200));
        let revision = e.revision();
        let area = Area::new(10, 20, 30, 40);
        let areas = BTreeMap::from([
            (1, vec![area, Area::new(500, 700, 900, 200)]),
            (3, vec![area]),
            (9, vec![area, area]),
        ]);
        assert_eq!(e.set_all_areas(&areas), 3);
        assert_ne!(e.revision(), revision);
        assert_eq!((e.selected(), e.mode()), (None, Mode::Draw));
        // Areas are kept within the page.
        let expected = BTreeMap::from([(1, vec![area, Area::new(0, 600, 600, 200)])]);
        assert_eq!(e.all_areas(), expected);
        e.select_group(1);
        assert_eq!(e.mode(), Mode::Select);
    }

    #[test]
    fn a_click_does_not_create_an_area() {
        let mut e = editor(GroupType::All, 1);
        draw(&mut e, pt(100, 100), pt(100, 100));
        assert!(e.areas().is_empty());
        assert_eq!(e.selected(), None);
    }

    #[test]
    fn moving_resizing_and_deselecting() {
        let mut e = editor(GroupType::All, 1);
        draw(&mut e, pt(100, 100), pt(200, 200));
        e.press(pt(150, 150));
        e.drag_to(pt(160, 145));
        // Leaving the page and coming back must not shift the area relative to the pointer.
        e.drag_to(pt(-500, 145));
        assert_eq!(e.selected_area(), Some(Area::new(0, 95, 100, 100)));
        e.drag_to(pt(160, 145));
        e.release();
        assert_eq!(e.selected_area(), Some(Area::new(110, 95, 100, 100)));

        assert_eq!(e.hover(pt(210, 195)), Hover::Corner(Corner::BottomRight));
        e.press(pt(210, 195));
        e.drag_to(pt(250, 300));
        e.release();
        assert_eq!(e.selected_area(), Some(Area::new(110, 95, 140, 205)));

        e.press(pt(500, 700));
        e.release();
        assert_eq!(e.selected(), None);
        assert_eq!(e.areas().len(), 1);
    }

    #[test]
    fn the_topmost_area_is_hit() {
        let mut e = editor(GroupType::All, 1);
        draw(&mut e, pt(0, 0), pt(200, 200));
        draw(&mut e, pt(100, 100), pt(300, 300));
        e.press(pt(150, 150));
        assert_eq!(e.selected(), Some(1));
        e.release();
        e.press(pt(50, 50));
        assert_eq!(e.selected(), Some(0));
    }

    #[test]
    fn splitting_keeps_the_order_and_covers_the_whole_area() {
        let mut e = editor(GroupType::All, 1);
        draw(&mut e, pt(0, 0), pt(101, 51));
        draw(&mut e, pt(300, 300), pt(400, 400));
        e.press(pt(50, 25));
        e.release();
        e.split_horizontally();
        let other = Area::new(300, 300, 100, 100);
        assert_eq!(e.areas(), [Area::new(0, 0, 50, 51), Area::new(50, 0, 51, 51), other]);
        e.press(pt(10, 25));
        e.release();
        e.split_vertically();
        assert_eq!(e.areas()[..2], [Area::new(0, 0, 50, 25), Area::new(0, 25, 50, 26)]);
    }

    #[test]
    fn equalizing_stays_within_the_page() {
        let mut e = editor(GroupType::All, 1);
        draw(&mut e, pt(0, 0), pt(200, 50));
        draw(&mut e, pt(550, 700), pt(600, 800));
        e.equalize_widths();
        e.equalize_heights();
        assert_eq!(e.areas(), [Area::new(0, 0, 200, 100), Area::new(400, 700, 200, 100)]);
    }

    #[test]
    fn equalizing_both_lengths() {
        let mut e = editor(GroupType::All, 1);
        draw(&mut e, pt(0, 0), pt(200, 50));
        draw(&mut e, pt(550, 700), pt(600, 800));
        e.equalize_sizes();
        assert_eq!(e.areas(), [Area::new(0, 0, 200, 100), Area::new(400, 700, 200, 100)]);

        // With a ratio, the common size has it as well.
        e.delete_all();
        e.set_ratio(Some(Ratio::new(1, 1)));
        draw(&mut e, pt(0, 0), pt(100, 100));
        e.set_ratio(None);
        draw(&mut e, pt(300, 300), pt(350, 500));
        e.select_group(0);
        e.set_ratio(Some(Ratio::new(1, 1)));
        e.equalize_sizes();
        assert_eq!(e.areas(), [Area::new(0, 0, 200, 200), Area::new(300, 300, 200, 200)]);
    }

    #[test]
    fn aligning_with_the_selected_area() {
        let first = Area::new(100, 100, 100, 50);
        let second = Area::new(300, 400, 200, 101);
        for (alignment, expected) in [
            (Alignment::Left, Area::new(300, 100, 100, 50)),
            (Alignment::Center, Area::new(350, 100, 100, 50)),
            (Alignment::Right, Area::new(400, 100, 100, 50)),
            (Alignment::Top, Area::new(100, 400, 100, 50)),
            (Alignment::Middle, Area::new(100, 425, 100, 50)),
            (Alignment::Bottom, Area::new(100, 451, 100, 50)),
        ] {
            let mut e = editor(GroupType::All, 1);
            e.paste(first);
            e.paste(second);
            e.align(alignment);
            assert_eq!(e.areas(), [expected, second], "{alignment:?}");
        }
    }

    #[test]
    fn aligning_without_a_selection() {
        let mut e = editor(GroupType::All, 1);
        e.align(Alignment::Left);
        e.paste(Area::new(100, 100, 100, 50));
        e.paste(Area::new(300, 400, 200, 100));
        e.select_group(0);
        e.align(Alignment::Right);
        assert_eq!(e.areas(), [Area::new(400, 100, 100, 50), Area::new(300, 400, 200, 100)]);
        e.align(Alignment::Top);
        assert_eq!(e.areas(), [Area::new(400, 100, 100, 50), Area::new(300, 100, 200, 100)]);
    }

    #[test]
    fn arranging_and_deleting_several_selected_areas() {
        let mut e = editor(GroupType::All, 1);
        let areas = [
            Area::new(10, 10, 100, 100),
            Area::new(300, 20, 150, 90),
            Area::new(20, 400, 100, 100),
        ];
        areas.into_iter().for_each(|area| e.paste(area));
        e.press(pt(50, 50));
        e.release();
        e.toggle_selected(pt(350, 50));
        assert_eq!((e.selected(), e.selected_count()), (Some(0), 2));
        e.align(Alignment::Top);
        e.equalize_sizes();
        let row = [Area::new(10, 10, 150, 100), Area::new(300, 10, 150, 100)];
        assert_eq!(e.areas(), [row[0], row[1], areas[2]]);

        // Another area takes the place of the first one.
        e.toggle_selected(pt(50, 50));
        assert_eq!((e.selected(), e.selected_count()), (Some(1), 1));
        // Nothing happens beside the areas.
        e.toggle_selected(pt(590, 790));
        e.toggle_selected(pt(50, 450));
        assert!(!e.is_selected(0) && e.is_selected(1) && e.is_selected(2));
        e.delete_selected();
        assert_eq!(e.areas(), [row[0]]);
        assert_eq!(e.selected_count(), 0);
    }

    #[test]
    fn a_mere_press_selects_a_single_area() {
        let mut e = editor(GroupType::All, 1);
        e.paste(Area::new(300, 300, 100, 100));
        e.paste(Area::new(0, 0, 100, 100));
        e.toggle_selected(pt(350, 350));
        assert_eq!(e.selected_count(), 2);
        // Resizing it to nothing discards this one only.
        e.press(pt(100, 100));
        e.drag_to(pt(0, 0));
        e.release();
        assert_eq!(e.areas(), [Area::new(300, 300, 100, 100)]);
    }

    #[test]
    fn pasting_never_hides_a_copy() {
        let mut e = editor(GroupType::Individual, 2);
        let area = Area::new(10, 10, 100, 100);
        e.paste(area);
        e.paste(area);
        assert_eq!(e.areas(), [area, Area::new(15, 15, 100, 100)]);
        // Another page has room at the original place.
        e.select_group(1);
        e.paste(area);
        assert_eq!(e.areas(), [area]);
    }

    #[test]
    fn groups_have_their_own_areas_and_views() {
        let mut e = editor(GroupType::OddEven, 5);
        draw(&mut e, pt(0, 0), pt(100, 100));
        assert_eq!(e.view(), View::Stacked);
        e.step_view(-1);
        assert_eq!(e.view(), View::Stacked);
        e.step_view(2);
        assert_eq!(e.view(), View::Page(2));
        assert_eq!(e.current_page(), 2);
        e.step_view(9);
        assert_eq!(e.view(), View::Page(4));

        e.select_group(1);
        assert_eq!(e.view(), View::Stacked);
        assert_eq!(e.current_page(), 1);
        assert_eq!(e.mode(), Mode::Draw);
        assert!(e.areas().is_empty());

        let area = vec![Area::new(0, 0, 100, 100)];
        let expected =
            [(0, area.clone()), (1, vec![]), (2, area.clone()), (3, vec![]), (4, area)];
        assert_eq!(e.areas_by_page(), expected);
    }
}
