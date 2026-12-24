//! Arrow keys move the focus to the closest control in that direction. The
//! D-pad sends the same keys, so every page works without a pointer.
use crate::ui::{App, Nav};
use i_slint_core::{
    accessibility::AccessibleStringProperty::{Checked, Id},
    item_tree::{ItemRc, ItemWeak, ParentItemTraversalMode::StopAtPopups},
    items::{Clip, Flickable, FocusReason, FocusScope, TextInput},
    window::WindowInner,
};
use slint::{ComponentHandle, Timer};
use std::{
    cell::{Cell, RefCell},
    ops::ControlFlow,
    time::Duration,
};

thread_local! {
    /// Where the focus was, for when its control goes away.
    static LAST: Cell<Option<Area>> = const { Cell::new(None) };
    /// What opened the panel beside the pictures, and where it was. A list
    /// comes back with new rows in the same places.
    static OPENER: RefCell<Option<(ItemWeak, Area)>> = const { RefCell::new(None) };
}

/// Left, top, right and bottom edge.
type Area = [f32; 4];

struct Stop {
    item: ItemRc,
    area: Area,
    /// The lists and pages it scrolls with, the innermost first.
    lists: Vec<ItemRc>,
    shown: bool,
}

fn area(item: &ItemRc) -> Area {
    let size = item.geometry().size;
    let at = item.map_to_window(item.geometry().origin);
    [at.x, at.y, at.x + size.width, at.y + size.height]
}

fn stop(item: &ItemRc) -> Option<Stop> {
    let ready = if let Some(keys) = item.downcast::<FocusScope>() {
        let keys = keys.as_pin_ref();
        // Controls have a scope without a width, so clicks pass through it.
        // The others cover a whole page.
        keys.enabled() && keys.focus_on_tab_navigation() && item.geometry().width() == 0.0
    } else {
        item.downcast::<TextInput>()
            .is_some_and(|text| text.as_pin_ref().enabled())
    };
    if !ready {
        return None;
    }
    let control = item.parent_item(StopAtPopups)?;
    let (mut lists, mut above) = (Vec::new(), Some(control.clone()));
    while let Some(item) = above {
        if let Some(clip) = item.downcast::<Clip>()
            && clip.as_pin_ref().is_visibility_clip()
            && clip.as_pin_ref().clip()
        {
            return None;
        }
        above = item.parent_item(StopAtPopups);
        if item.downcast::<Flickable>().is_some() {
            lists.push(item);
        }
    }
    Some(Stop {
        item: item.clone(),
        area: area(&control),
        lists,
        shown: control.is_visible(),
    })
}

/// How far `to` is, and whether it lies off to the side. Nothing if it isn't
/// that way at all.
fn distance(from: Area, to: Area, way: i32) -> Option<(bool, f32)> {
    // Turn both, so that forward is always toward larger numbers.
    let turn = |[left, top, right, bottom]: Area| match way {
        0 => [-right, -left, top, bottom],
        1 => [left, right, top, bottom],
        2 => [-bottom, -top, left, right],
        _ => [top, bottom, left, right],
    };
    let ([_, end, a, b], [start, far, c, d]) = (turn(from), turn(to));
    let beside = (c - b).max(a - d).max(0.0);
    let ahead = if beside > 0.0 {
        start > end - 1.0
    } else {
        start + far > 2.0 * end
    };
    let skew = ((a + b) - (c + d)).abs() / 2.0;
    ahead.then(|| {
        (
            beside > 0.0,
            (start - end).max(0.0) + 3.0 * beside + 0.2 * skew,
        )
    })
}

/// Finish a list before moving on to the page around it, and that page before
/// the two bars at the top, which end at `bars`.
fn next<'a>(
    stops: &'a [Stop],
    mut from: Area,
    lists: &[ItemRc],
    bars: f32,
    way: i32,
) -> Option<&'a Stop> {
    let sideways = way < 2;
    let bar = |[_, _, _, bottom]: Area| bottom <= bars;
    for n in 0..=lists.len() {
        let (inner, scope) = (n.checked_sub(1).map(|n| &lists[n]), lists.get(n));
        if let Some(list) = inner {
            // Leave from the visible part of what has scrolled.
            let [left, top, right, bottom] = area(list);
            from = [
                from[0].clamp(left, right.max(left)),
                from[1].clamp(top, bottom.max(top)),
                from[2].clamp(left, right.max(left)),
                from[3].clamp(top, bottom.max(top)),
            ];
        }
        let found = stops
            .iter()
            .filter(|s| scope.is_none_or(|list| s.lists.contains(list)))
            .filter(|s| inner.is_none_or(|list| !s.lists.contains(list)))
            // Only this list itself can scroll to more.
            .filter(|s| s.shown || (scope.is_some() && s.lists.first() == scope))
            .filter_map(|s| Some((distance(from, s.area, way)?, s)))
            // Leaving a row sideways must not end in another row, and the
            // bars are above, not beside.
            .filter(|((aside, _), s)| {
                !(sideways && *aside) || !((n == 0 && scope.is_some()) || bar(from) || bar(s.area))
            })
            .min_by(|((aside, a), _), ((other, b), _)| {
                (!sideways && *aside)
                    .cmp(&(!sideways && *other))
                    .then(a.total_cmp(b))
            });
        if let Some((_, stop)) = found {
            return Some(stop);
        }
    }
    None
}

fn stops(app: &App) -> Vec<Stop> {
    let mut stops = Vec::new();
    if let Some(root) = WindowInner::from_pub(app.window()).try_component() {
        ItemRc::new_root(root).visit_descendants(|item| {
            stops.extend(stop(item));
            ControlFlow::<()>::Continue(())
        });
    }
    stops
}

fn focused(app: &App) -> Option<ItemRc> {
    let window = WindowInner::from_pub(app.window());
    window.focus_item.borrow().upgrade()
}

fn focus(app: &App, to: &Stop) {
    LAST.set(Some(to.area));
    WindowInner::from_pub(app.window()).set_focus_item(&to.item, true, FocusReason::TabNavigation);
}

/// Some controls disappear when they are used, and keys would then go nowhere.
/// Before each key, go on from the control that took its place, or from the page.
pub fn keep(app: &App) {
    if let Some(item) = focused(app) {
        if let Some(at) = stop(&item) {
            LAST.set(Some(at.area));
        }
        return;
    }
    refocus(app);
}

fn refocus(app: &App) {
    let same = |a: Area| {
        LAST.get()
            .is_some_and(|b| (0..4).all(|i| (a[i] - b[i]).abs() < 1.0))
    };
    match stops(app).iter().find(|s| s.shown && same(s.area)) {
        Some(to) => focus(app, to),
        None => app.invoke_take_keys(),
    }
}

/// A new page starts where the player most likely wants to go.
fn home(stops: &[Stop]) -> Option<&Stop> {
    stops.iter().find(|s| {
        s.shown
            && (s.item.parent_item(StopAtPopups))
                .and_then(|item| item.accessible_string_property(Id))
                .is_some_and(|id| id == "home")
    })
}

/// Continue in the panel beside the pictures. It is the only part there that scrolls.
fn enter(app: &App) {
    let stops = stops(app);
    let mut panel = stops.iter().filter(|s| !s.lists.is_empty());
    let Some(first) = panel.clone().next().filter(|_| app.get_page().is_empty()) else {
        return;
    };
    let checked = |s: &&Stop| {
        s.item
            .parent_item(StopAtPopups)
            .and_then(|item| item.accessible_string_property(Checked))
            .is_some_and(|value| value == "true")
    };
    // The chosen kind of action, or else what comes below the title and Done.
    let to = panel
        .clone()
        .find(checked)
        .or_else(|| panel.find(|s| s.area[1] >= first.area[3]));
    focus(app, to.unwrap_or(first));
}

pub fn bind(app: &App) {
    let nav = app.global::<Nav>();
    let weak = app.as_weak();
    nav.on_go(move |way| {
        let Some(app) = weak.upgrade() else { return };
        let stops = stops(&app);
        let focused = focused(&app);
        let at = focused.and_then(|item| stops.iter().find(|s| s.item == item));
        let any = || home(&stops).or_else(|| stops.iter().find(|s| at.is_none() && s.shown));
        let to = match at.map(|s| s.area).or(LAST.get()) {
            Some(from) => {
                let lists = at.map_or(&[][..], |s| &s.lists);
                next(&stops, from, lists, app.get_bar_height(), way)
                    .or_else(|| any().filter(|_| at.is_none()))
            }
            None => any(),
        };
        if let Some(to) = to {
            focus(&app, to);
        }
    });
    let weak = app.as_weak();
    nav.on_enter(move || {
        let Some(app) = weak.upgrade() else { return };
        // After a click with the mouse, the focus isn't on a control.
        let Some(opener) = focused(&app).and_then(|item| stop(&item)) else {
            return;
        };
        OPENER.set(Some((opener.item.downgrade(), opener.area)));
        let weak = weak.clone();
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(app) = weak.upgrade() {
                enter(&app);
            }
        });
    });
    let weak = app.as_weak();
    nav.on_leave(move || {
        let Some((item, area)) = OPENER.take() else {
            return;
        };
        let weak = weak.clone();
        // The list or picture that comes back isn't there yet.
        Timer::single_shot(Duration::ZERO, move || {
            let Some(app) = weak.upgrade() else { return };
            if focused(&app).is_some_and(|item| stop(&item).is_some()) {
                return;
            }
            match item.upgrade().as_ref().and_then(stop) {
                Some(to) => focus(&app, &to),
                None => {
                    LAST.set(Some(area));
                    refocus(&app);
                }
            }
        });
    });
}

#[test]
fn arrows_know_what_lies_ahead() {
    let from = [100.0, 100.0, 200.0, 140.0];
    let below = distance(from, [120.0, 300.0, 180.0, 340.0], 3).unwrap();
    assert!(!below.0);
    for way in 0..3 {
        assert_eq!(distance(from, [120.0, 300.0, 180.0, 340.0], way), None);
    }
    let beside = [260.0, 100.0, 300.0, 140.0];
    assert!(distance(from, beside, 1).is_some_and(|d| !d.0));
    assert_eq!(distance(from, beside, 0), None);
    // Closer, but off to the side.
    let aside = distance(from, [220.0, 150.0, 260.0, 190.0], 3).unwrap();
    assert!(aside.0 && aside.1 < below.1);
    // Of two in line, the one with the closer center wins.
    let wide = distance(from, [0.0, 160.0, 110.0, 200.0], 3);
    assert!(distance(from, [110.0, 160.0, 190.0, 200.0], 3) < wide);
}
