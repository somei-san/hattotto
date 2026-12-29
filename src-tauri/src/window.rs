use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tauri::{
    AppHandle, Emitter, Manager, Monitor, PhysicalPosition, PhysicalSize, State, WebviewUrl,
    WebviewWindowBuilder,
};

use crate::i18n::{self, Msg};
use crate::inbox::NoteRequest;
use crate::model::{
    clamp_opacity, clamp_zoom, is_valid_color_key, resolve_color_avoiding, AppState, Note,
    RecoverMutex, COLOR_DEFS, DEFAULT_POSITION, DEFAULT_SIZE,
};
use crate::persistence::save_notes;

// ── Monitor geometry (pure functions for testability) ────────

/// Logical bounds of a monitor or window: (x, y, width, height).
#[derive(Clone, Copy)]
pub(crate) struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    fn overlaps(&self, other: &Rect) -> bool {
        self.x < other.x + other.w
            && other.x < self.x + self.w
            && self.y < other.y + other.h
            && other.y < self.y + self.h
    }
}

/// Check if (x, y) is inside any monitor (with 50px margin).
/// Returns the original coordinates if inside, or default position
/// offset from `primary_origin` if outside all monitors.
pub(crate) fn clamp_position(
    x: f64,
    y: f64,
    monitors: &[Rect],
    primary_origin: (f64, f64),
) -> (f64, f64) {
    for m in monitors {
        if x >= m.x && x < m.x + m.w - 50.0 && y >= m.y && y < m.y + m.h - 50.0 {
            return (x, y);
        }
    }
    (
        primary_origin.0 + DEFAULT_POSITION.0,
        primary_origin.1 + DEFAULT_POSITION.1,
    )
}

// ── Note Creation Helper ────────────────────────────────────

const CASCADE_STEP: f64 = 30.0;
/// Gap between the anchor and a new note placed beside it.
const BESIDE_GAP: f64 = 10.0;

/// A window as seen when choosing the anchor of a new note.
pub(crate) struct WindowSnapshot {
    pub label: String,
    pub focused: bool,
    /// Physical outer position.
    pub position: (i32, i32),
    /// Physical outer size.
    pub size: (u32, u32),
    pub scale_factor: f64,
}

impl WindowSnapshot {
    fn is_note(&self) -> bool {
        self.label.starts_with("note-")
    }

    fn logical_rect(&self) -> Rect {
        let sf = self.scale_factor;
        Rect {
            x: self.position.0 as f64 / sf,
            y: self.position.1 as f64 / sf,
            w: self.size.0 as f64 / sf,
            h: self.size.1 as f64 / sf,
        }
    }
}

/// The note a new note is placed relative to, in logical coordinates.
pub(crate) struct Anchor {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Whether the anchor note has no content yet.
    pub empty: bool,
}

impl Anchor {
    pub(crate) fn new(window: &WindowSnapshot, empty: bool) -> Self {
        let Rect { x, y, w, h } = window.logical_rect();
        Self { x, y, w, h, empty }
    }
}

/// The note window a new note should be placed relative to.
/// `anchor_label` names it explicitly (the note whose button or context menu
/// was used); otherwise the focused note window is used. Non-note windows
/// (settings, trash) are never anchors.
pub(crate) fn pick_anchor<'a>(
    windows: &'a [WindowSnapshot],
    anchor_label: Option<&str>,
) -> Option<&'a WindowSnapshot> {
    let is_anchor = |w: &&WindowSnapshot| match anchor_label {
        Some(label) => w.label == label,
        None => w.focused,
    };
    windows.iter().filter(|w| w.is_note()).find(is_anchor)
}

/// Whether the note shown in the window `label` has no content. A window
/// without a matching note counts as empty.
pub(crate) fn anchor_is_empty(notes: &[Note], label: &str) -> bool {
    match notes.iter().find(|n| label == format!("note-{}", n.id)) {
        Some(note) => note.is_empty(),
        None => true,
    }
}

/// Logical bounds of every note window, used to avoid covering other notes.
pub(crate) fn note_rects(windows: &[WindowSnapshot]) -> Vec<Rect> {
    windows
        .iter()
        .filter(|w| w.is_note())
        .map(WindowSnapshot::logical_rect)
        .collect()
}

/// Position of a new note, kept inside the anchor's monitor (`monitors` are
/// work areas) so it never jumps to the default position near an edge.
/// - Anchor with content: beside it so it stays readable (see `beside`)
/// - Empty anchor: slightly down-right of it, so the user can line up many
///   blank notes in a row before writing them
/// - No anchor: cascade from the default position by the number of notes
pub(crate) fn new_note_position(
    anchor: Option<&Anchor>,
    size: (f64, f64),
    monitors: &[Rect],
    notes: &[Rect],
    note_count: usize,
) -> (f64, f64) {
    let Some(a) = anchor else {
        let offset = ((note_count % 20) as f64) * CASCADE_STEP;
        return (DEFAULT_POSITION.0 + offset, DEFAULT_POSITION.1 + offset);
    };
    let Some(m) = nearest_monitor(a, monitors) else {
        return (a.x + CASCADE_STEP, a.y + CASCADE_STEP);
    };
    let cascade = || {
        (
            place_on_axis(a.x, m.x, m.w, size.0),
            place_on_axis(a.y, m.y, m.h, size.1),
        )
    };
    if a.empty {
        return cascade();
    }
    beside(a, size, m, notes).unwrap_or_else(cascade)
}

/// The monitor the anchor is on. The anchor's top-left can be off every
/// monitor (dragged past the left edge, or in a gap between monitors), so
/// fall back to the nearest one.
fn nearest_monitor<'a>(a: &Anchor, monitors: &'a [Rect]) -> Option<&'a Rect> {
    let distance = |m: &Rect| {
        let dx = (m.x - a.x).max(a.x - (m.x + m.w)).max(0.0);
        let dy = (m.y - a.y).max(a.y - (m.y + m.h)).max(0.0);
        dx * dx + dy * dy
    };
    monitors
        .iter()
        .min_by(|p, q| distance(p).total_cmp(&distance(q)))
}

/// Position of the settings screen's preview: right of the settings window
/// (`a`), or left of it when the right doesn't fit in the monitor. Unlike a
/// new note it never goes below or above, and it may cover notes, since it
/// only shows for a moment. When neither side fits, it is pushed into the
/// monitor from the right and covers the settings window.
pub(crate) fn preview_position(a: &Anchor, size: (f64, f64), monitors: &[Rect]) -> (f64, f64) {
    let right = a.x + a.w + BESIDE_GAP;
    let Some(m) = nearest_monitor(a, monitors) else {
        return (right, a.y);
    };
    let y = a.y.min(m.y + m.h - size.1).max(m.y);
    let left = a.x - size.0 - BESIDE_GAP;
    let x = if right + size.0 <= m.x + m.w {
        right
    } else if left >= m.x {
        left
    } else {
        right.min(m.x + m.w - size.0).max(m.x)
    };
    (x, y)
}

/// A spot right of, left of, below or above the anchor (in that order) that
/// fits in the monitor. Prefers the first one that doesn't cover another note
/// (`notes`); when every spot does, takes the first that fits anyway.
fn beside(a: &Anchor, size: (f64, f64), m: &Rect, notes: &[Rect]) -> Option<(f64, f64)> {
    let fits = |&(x, y): &(f64, f64)| {
        x >= m.x && x + size.0 <= m.x + m.w && y >= m.y && y + size.1 <= m.y + m.h
    };
    let is_free = |&(x, y): &(f64, f64)| {
        let new = Rect {
            x,
            y,
            w: size.0,
            h: size.1,
        };
        !notes.iter().any(|n| n.overlaps(&new))
    };
    // Align with the anchor's top (or left) edge, shifted only as much as
    // needed to stay inside the monitor
    let aligned_y = a.y.min(m.y + m.h - size.1).max(m.y);
    let aligned_x = a.x.min(m.x + m.w - size.0).max(m.x);
    let spots: Vec<(f64, f64)> = [
        (a.x + a.w + BESIDE_GAP, aligned_y),
        (a.x - size.0 - BESIDE_GAP, aligned_y),
        (aligned_x, a.y + a.h + BESIDE_GAP),
        (aligned_x, a.y - size.1 - BESIDE_GAP),
    ]
    .into_iter()
    .filter(fits)
    .collect();
    spots
        .iter()
        .copied()
        .find(is_free)
        .or_else(|| spots.first().copied())
}

/// One axis of `new_note_position`: step forward from the anchor, or step
/// back when that doesn't fit, so the new note never lands exactly on an
/// anchor already at the far edge.
fn place_on_axis(anchor: f64, start: f64, len: f64, size: f64) -> f64 {
    let limit = start + len - size;
    let forward = anchor + CASCADE_STEP;
    if forward <= limit {
        forward.max(start)
    } else {
        (anchor - CASCADE_STEP).min(limit).max(start)
    }
}

// ── Arrange Notes ───────────────────────────────────────────

/// Gap between notes when arranging, and between notes and the monitor edge
/// when lining them up from the top-left (`arrange_positions`).
const ARRANGE_GAP: f64 = 10.0;
/// Slack for comparing logical coordinates, which come from physical pixels
/// divided by the scale factor and can miss an exact edge by a hair.
const ARRANGE_EPSILON: f64 = 0.5;
/// After this many overflow layers the offset starts over, so layers never
/// walk off the monitor.
const ARRANGE_MAX_LAYERS: usize = 10;

/// The order notes are arranged in: top to bottom, then left to right by
/// their current position, so their relative layout survives as far as it can.
pub(crate) fn arrange_order(rects: &[Rect]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..rects.len()).collect();
    order.sort_by(|&a, &b| {
        rects[a]
            .y
            .total_cmp(&rects[b].y)
            .then(rects[a].x.total_cmp(&rects[b].x))
    });
    order
}

/// Positions that gather notes of `sizes` (already in arrange order) into the
/// top-left of monitor `m` (a work area). Each note keeps its size; notes go
/// left to right with `ARRANGE_GAP` between them and wrap to the next row at
/// the right edge. Notes that don't fit below the last row start a new layer
/// from the top-left, shifted down-right by `CASCADE_STEP` so the ones
/// underneath stay visible.
pub(crate) fn arrange_positions(sizes: &[(f64, f64)], m: &Rect) -> Vec<(f64, f64)> {
    let right = m.x + m.w - ARRANGE_GAP;
    let bottom = m.y + m.h - ARRANGE_GAP;
    let mut layer = 0;
    let origin = |layer: usize| {
        let offset = (layer % ARRANGE_MAX_LAYERS) as f64 * CASCADE_STEP;
        (m.x + ARRANGE_GAP + offset, m.y + ARRANGE_GAP + offset)
    };
    let (mut x, mut y) = origin(layer);
    let mut row_h: f64 = 0.0;
    let mut row_empty = true;
    let mut layer_empty = true;
    sizes
        .iter()
        .map(|&(w, h)| {
            if !row_empty && x + w > right {
                x = origin(layer).0;
                y += row_h + ARRANGE_GAP;
                row_h = 0.0;
                row_empty = true;
            }
            if !layer_empty && y + h > bottom {
                layer += 1;
                (x, y) = origin(layer);
                row_h = 0.0;
                row_empty = true;
                layer_empty = true;
            }
            // A note larger than the monitor still starts inside it
            let pos = (x.min(m.x + m.w - w).max(m.x), y.min(m.y + m.h - h).max(m.y));
            x += w + ARRANGE_GAP;
            row_h = row_h.max(h);
            row_empty = false;
            layer_empty = false;
            pos
        })
        .collect()
}

/// Positions that gather every note around the focused one, `rects[focus]`,
/// which stays where it is. Indexed like `rects`.
///
/// The other notes go nearest first (by their current distance to the focused
/// note): each takes the free spot beside an already placed note (right, left,
/// below or above, aligned to either edge or to the monitor edge, `ARRANGE_GAP`
/// apart) that is inside
/// monitor `m` and closest to the focused note's center, preferring the side
/// the note is on now. Near a monitor edge the group so grows toward the free
/// side.
///
/// Notes that find no free spot are stacked on the focused note (`stack_on`).
/// When that leaves more notes overlapping than a grid built on the focused
/// note would (`grid_around`), the grid is used instead.
pub(crate) fn arrange_around(rects: &[Rect], focus: usize, m: &Rect) -> Vec<(f64, f64)> {
    let f = &rects[focus];
    let center = (f.x + f.w / 2.0, f.y + f.h / 2.0);
    let distance = |x: f64, y: f64, w: f64, h: f64| {
        let dx = x + w / 2.0 - center.0;
        let dy = y + h / 2.0 - center.1;
        dx * dx + dy * dy
    };
    let mut rest: Vec<usize> = (0..rects.len()).filter(|&i| i != focus).collect();
    rest.sort_by(|&a, &b| {
        let (p, q) = (&rects[a], &rects[b]);
        distance(p.x, p.y, p.w, p.h)
            .total_cmp(&distance(q.x, q.y, q.w, q.h))
            .then(a.cmp(&b))
    });

    let mut positions: Vec<(f64, f64)> = rects.iter().map(|r| (r.x, r.y)).collect();
    let mut placed = vec![Rect { ..*f }];
    let mut unplaced: Vec<usize> = Vec::new();
    for &i in &rest {
        let (w, h) = (rects[i].w, rects[i].h);
        let from_here = |r: &Rect| {
            let (dx, dy) = (r.x - rects[i].x, r.y - rects[i].y);
            dx * dx + dy * dy
        };
        let best = placed
            .iter()
            .flat_map(|p| {
                [
                    (p.x + p.w + ARRANGE_GAP, p.y),
                    (p.x - w - ARRANGE_GAP, p.y),
                    (p.x, p.y + p.h + ARRANGE_GAP),
                    (p.x, p.y - h - ARRANGE_GAP),
                    (p.x + p.w + ARRANGE_GAP, p.y + p.h - h),
                    (p.x - w - ARRANGE_GAP, p.y + p.h - h),
                    (p.x + p.w - w, p.y + p.h + ARRANGE_GAP),
                    (p.x + p.w - w, p.y - h - ARRANGE_GAP),
                    // Flush with the monitor edge, so the strips left between
                    // the group and the edge are used too
                    (m.x, p.y),
                    (m.x + m.w - w, p.y),
                    (p.x, m.y),
                    (p.x, m.y + m.h - h),
                    (m.x, p.y + p.h + ARRANGE_GAP),
                    (m.x + m.w - w, p.y + p.h + ARRANGE_GAP),
                    (p.x + p.w + ARRANGE_GAP, m.y),
                    (p.x + p.w + ARRANGE_GAP, m.y + m.h - h),
                ]
            })
            .map(|(x, y)| Rect { x, y, w, h })
            .filter(|r| {
                r.x >= m.x - ARRANGE_EPSILON
                    && r.y >= m.y - ARRANGE_EPSILON
                    && r.x + w <= m.x + m.w + ARRANGE_EPSILON
                    && r.y + h <= m.y + m.h + ARRANGE_EPSILON
            })
            .filter(|r| !placed.iter().any(|p| too_close(r, p)))
            // Ties (e.g. right and left of the focused note) go to the spot
            // nearer the note's current place, so it stays on its side
            .min_by(|a, b| {
                distance(a.x, a.y, w, h)
                    .total_cmp(&distance(b.x, b.y, w, h))
                    .then(from_here(a).total_cmp(&from_here(b)))
            });
        match best {
            Some(r) => {
                positions[i] = (r.x, r.y);
                placed.push(r);
            }
            None => unplaced.push(i),
        }
    }
    if unplaced.is_empty() {
        return positions;
    }
    let (grid, grid_overflow) = grid_around(rects, focus, &rest, m);
    if grid_overflow < unplaced.len() {
        return grid;
    }
    for (layer, &i) in unplaced.iter().enumerate() {
        positions[i] = stack_on(f, (rects[i].w, rects[i].h), layer, m);
    }
    positions
}

/// Position of a note that has no free spot: on the focused note `f`, shifted
/// down-right by `CASCADE_STEP` per `layer` (from 0), kept inside monitor `m`.
fn stack_on(f: &Rect, (w, h): (f64, f64), layer: usize, m: &Rect) -> (f64, f64) {
    let offset = (layer % ARRANGE_MAX_LAYERS + 1) as f64 * CASCADE_STEP;
    (
        (f.x + offset).min(m.x + m.w - w).max(m.x),
        (f.y + offset).min(m.y + m.h - h).max(m.y),
    )
}

/// Whether two notes overlap or sit closer than `ARRANGE_GAP`.
fn too_close(a: &Rect, b: &Rect) -> bool {
    // A little slack so notes exactly ARRANGE_GAP apart don't count
    let gap = ARRANGE_GAP - 0.5;
    a.x < b.x + b.w + gap && b.x < a.x + a.w + gap && a.y < b.y + b.h + gap && b.y < a.y + a.h + gap
}

/// `arrange_around`'s fallback: a grid whose cells are the size of the largest
/// note, laid on the focused note so it keeps its own cell. The other notes
/// (`rest`, nearest first) fill the cells inside monitor `m` nearest the
/// focused note first; notes beyond the last cell are stacked (`stack_on`).
/// Also returns how many notes were stacked.
fn grid_around(rects: &[Rect], focus: usize, rest: &[usize], m: &Rect) -> (Vec<(f64, f64)>, usize) {
    let f = &rects[focus];
    let cell_w = rects.iter().map(|r| r.w).fold(0.0, f64::max) + ARRANGE_GAP;
    let cell_h = rects.iter().map(|r| r.h).fold(0.0, f64::max) + ARRANGE_GAP;
    let steps = |start: f64, origin: f64, len: f64, cell: f64| {
        let first = ((origin - ARRANGE_EPSILON - start) / cell).ceil() as i64;
        let last =
            ((origin + len + ARRANGE_EPSILON - (cell - ARRANGE_GAP) - start) / cell).floor() as i64;
        first..=last
    };
    let center = (f.x + cell_w / 2.0, f.y + cell_h / 2.0);
    let mut cells: Vec<(f64, f64)> = steps(f.x, m.x, m.w, cell_w)
        .flat_map(|kx| steps(f.y, m.y, m.h, cell_h).map(move |ky| (kx, ky)))
        .filter(|&k| k != (0, 0))
        .map(|(kx, ky)| (f.x + kx as f64 * cell_w, f.y + ky as f64 * cell_h))
        .collect();
    cells.sort_by(|a, b| {
        let d = |c: &(f64, f64)| {
            let (dx, dy) = (c.0 + cell_w / 2.0 - center.0, c.1 + cell_h / 2.0 - center.1);
            dx * dx + dy * dy
        };
        d(a).total_cmp(&d(b))
            .then(a.1.total_cmp(&b.1))
            .then(a.0.total_cmp(&b.0))
    });

    let mut positions: Vec<(f64, f64)> = rects.iter().map(|r| (r.x, r.y)).collect();
    for (k, &i) in rest.iter().enumerate() {
        positions[i] = match cells.get(k) {
            Some(&cell) => cell,
            None => stack_on(f, (rects[i].w, rects[i].h), k - cells.len(), m),
        };
    }
    (positions, rest.len().saturating_sub(cells.len()))
}

fn window_snapshots(app: &AppHandle) -> Vec<WindowSnapshot> {
    app.webview_windows()
        .into_iter()
        .filter_map(|(label, win)| {
            let pos = win.outer_position().ok()?;
            let size = win.outer_size().ok()?;
            Some(WindowSnapshot {
                focused: win.is_focused().unwrap_or(false),
                position: (pos.x, pos.y),
                size: (size.width, size.height),
                scale_factor: win.scale_factor().ok()?,
                label,
            })
        })
        .collect()
}

/// Create a new note relative to the anchor note (see `pick_anchor` and
/// `new_note_position`) and open its window.
/// Shared by create_note command, app menu, context menu, and tray menu.
pub(crate) fn create_note_with_window(
    app: &AppHandle,
    state: &AppState,
    anchor_label: Option<&str>,
) -> Note {
    let note = place_new_note(app, state, anchor_label, None);
    open_note_window_as(app, &note, Opening::ByUser);
    let snapshot = {
        let mut notes = state.notes.recover();
        notes.push(note.clone());
        notes.clone()
    };
    if let Err(e) = save_notes(state, &snapshot) {
        log::error!("save notes error: {}", e);
    }
    note
}

/// Create the note requested through the CLI. The note only appears once it is
/// saved: on `Err` nothing is left behind, so the caller can safely retry.
/// The window doesn't take focus, since the user may be typing in another note.
pub(crate) fn add_note_with_window(
    app: &AppHandle,
    state: &AppState,
    request: &NoteRequest,
) -> Result<(), String> {
    let note = place_new_note(app, state, None, Some(request));
    let mut snapshot = state.notes.recover().clone();
    snapshot.push(note.clone());
    save_notes(state, &snapshot)?;
    *state.notes.recover() = snapshot;
    open_note_window_as(app, &note, Opening::InBackground);
    Ok(())
}

/// A new note with its color, zoom and position decided. Neither saved nor shown yet.
fn place_new_note(
    app: &AppHandle,
    state: &AppState,
    anchor_label: Option<&str>,
    request: Option<&NoteRequest>,
) -> Note {
    let (default_color, default_zoom) = {
        let settings = state.settings.recover();
        (settings.default_color.clone(), settings.default_zoom)
    };
    // "random" avoids colors already used by open notes (#119)
    let color = {
        let notes = state.notes.recover();
        let color = request
            .and_then(|r| r.color.as_deref())
            .unwrap_or(&default_color);
        resolve_color_avoiding(color, notes.iter().map(|n| n.color.as_str()))
    };
    // Read the live windows rather than the saved notes: geometry is saved
    // with a debounce and may lag right after the user drags a note.
    let windows = window_snapshots(app);
    let anchor_window = pick_anchor(&windows, anchor_label);
    let monitors = work_area_rects(app);
    let mut n = Note::new(&color);
    n.zoom = default_zoom;
    if let Some(r) = request {
        n.id = r.id.clone();
        n.content = r.content.clone();
    }
    // Only read the notes under the lock; monitor queries stay outside it
    let (x, y) = {
        let notes = state.notes.recover();
        let anchor = anchor_window.map(|w| Anchor::new(w, anchor_is_empty(&notes, &w.label)));
        new_note_position(
            anchor.as_ref(),
            (n.width, n.height),
            &monitors,
            &note_rects(&windows),
            notes.len(),
        )
    };
    // Save the position the window will actually open at
    (n.x, n.y) = clamp_to_screen(app, x, y);
    n
}

// ── Window Management ───────────────────────────────────────

/// モニターの論理座標範囲を確認し、付箋の位置が全モニター外なら
/// プライマリモニター上のデフォルト位置にクランプする。
/// モニター情報が取得できない場合は検証不能なので元の座標をそのまま返す。
fn clamp_to_screen(app: &AppHandle, x: f64, y: f64) -> (f64, f64) {
    let rects = monitor_rects(app);
    if rects.is_empty() {
        return (x, y);
    }
    let primary_origin = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| {
            let sf = m.scale_factor();
            (m.position().x as f64 / sf, m.position().y as f64 / sf)
        })
        .unwrap_or((0.0, 0.0));
    clamp_position(x, y, &rects, primary_origin)
}

/// Logical bounds of all monitors. Empty when they can't be retrieved.
fn monitor_rects(app: &AppHandle) -> Vec<Rect> {
    logical_rects(app, |m| (*m.position(), *m.size()))
}

/// Logical work areas (excluding the menu bar and Dock) of all monitors.
fn work_area_rects(app: &AppHandle) -> Vec<Rect> {
    logical_rects(app, |m| (m.work_area().position, m.work_area().size))
}

fn logical_rects(
    app: &AppHandle,
    bounds: impl Fn(&Monitor) -> (PhysicalPosition<i32>, PhysicalSize<u32>),
) -> Vec<Rect> {
    let Ok(monitors) = app.available_monitors() else {
        return Vec::new();
    };
    monitors
        .iter()
        .map(|m| {
            let sf = m.scale_factor();
            let (pos, size) = bounds(m);
            Rect {
                x: pos.x as f64 / sf,
                y: pos.y as f64 / sf,
                w: size.width as f64 / sf,
                h: size.height as f64 / sf,
            }
        })
        .collect()
}

pub(crate) fn open_note_window(app: &AppHandle, note: &Note) {
    open_note_window_as(app, note, Opening::Existing);
}

/// Why a note window is being opened.
#[derive(Clone, Copy, PartialEq)]
enum Opening {
    /// The user just created the note: ready to type without a click.
    ByUser,
    /// A note that already existed (startup, restore from trash).
    Existing,
    /// Created through the CLI: doesn't take focus.
    InBackground,
}

/// `new=1` tells note.js to place the caret in the note.
fn note_url(id: &str, opening: Opening) -> String {
    let new = if opening == Opening::ByUser {
        "&new=1"
    } else {
        ""
    };
    format!("note.html?id={id}{new}")
}

fn open_note_window_as(app: &AppHandle, note: &Note, opening: Opening) {
    let label = format!("note-{}", note.id);
    let url = note_url(&note.id, opening);

    let (x, y) = clamp_to_screen(app, note.x, note.y);
    let win = match WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into()))
        .title("") // No title for Stickies-like feel
        .inner_size(note.width, note.height)
        .min_inner_size(200.0, 150.0)
        .position(x, y)
        .decorations(false)
        .transparent(true)
        .always_on_top(note.pinned)
        .focused(opening != Opening::InBackground)
        .accept_first_mouse(true)
        .visible(true)
        // Tauri の既定 drag-drop ハンドラは WKWebView 標準の HTML5 drag/drop を握りつぶし、
        // Finder / ブラウザからドラッグした画像が DataTransfer.files に届かなくなる。
        // 付箋ウィンドウだけ無効化し、ドロップは note.js 側の HTML5 API で処理する
        .disable_drag_drop_handler()
        .build()
    {
        Ok(win) => win,
        Err(e) => {
            log::error!("open note window error: note={} err={}", note.id, e);
            return;
        }
    };

    // Bring other notes to front when this window receives native focus.
    // Using WindowEvent::Focused is more reliable than JS focus events, as it
    // fires after macOS animations complete (e.g. Mission Control, app switching).
    let app_handle = app.clone();
    let note_id = note.id.clone();
    win.on_window_event(move |event| {
        if let tauri::WindowEvent::Focused(true) = event {
            remember_focused_note(&app_handle, &note_id);
            bring_others_to_front(&app_handle, &note_id);
        }
    });
}

/// Remember the note the user focused, for `arrange_notes`. Focus that the app
/// moves around itself is not the user's choice and is ignored: that of
/// `bring_others_to_front` (within its cooldown) and of windows the app
/// reopens (`mark_app_driven_focus`).
fn remember_focused_note(app: &AppHandle, note_id: &str) {
    let state: State<AppState> = app.state();
    let programmatic =
        state.last_bring_to_front.recover().elapsed() < std::time::Duration::from_millis(500);
    if !programmatic {
        *state.last_focused_note.recover() = Some(format!("note-{}", note_id));
    }
}

/// Mark the focus changes about to happen as the app's own, not the user's:
/// `remember_focused_note` skips them, and so does `bring_others_to_front`,
/// which would only repeat them. Shares `bring_others_to_front`'s cooldown.
fn mark_app_driven_focus(app: &AppHandle) {
    *app.state::<AppState>().last_bring_to_front.recover() = Instant::now();
}

/// Bring all other note windows to the front when one note receives focus.
/// Includes a 500ms cooldown to prevent cascading calls from programmatic set_focus().
fn bring_others_to_front(app: &AppHandle, caller_id: &str) {
    let state: State<AppState> = app.state();

    if !state.settings.recover().bring_all_to_front {
        return;
    }

    {
        let mut last = state.last_bring_to_front.recover();
        if last.elapsed() < std::time::Duration::from_millis(500) {
            return;
        }
        *last = Instant::now();
    }

    let ids: Vec<String> = {
        let notes = state.notes.recover();
        notes
            .iter()
            .filter(|n| n.id != caller_id)
            .map(|n| n.id.clone())
            .collect()
    };

    for id in &ids {
        if let Some(win) = app.get_webview_window(&format!("note-{}", id)) {
            let _ = win.show();
            let _ = win.set_focus();
        }
    }
    // Re-focus the caller so it stays on top
    if let Some(win) = app.get_webview_window(&format!("note-{}", caller_id)) {
        let _ = win.set_focus();
    }
}

// ── Window Management (Settings) ────────────────────────────

const VALID_TABS: &[&str] = &["settings", "help"];

pub(crate) fn open_settings_window(app: &AppHandle, tab: Option<&str>) {
    let tab = tab.filter(|t| VALID_TABS.contains(t));
    if let Some(win) = app.get_webview_window("settings") {
        if let Some(t) = tab {
            let _ = win.emit("switch-tab", t);
        }
        let _ = win.set_focus();
        return;
    }
    let url = match tab {
        Some(t) => format!("settings.html?tab={}", t),
        None => "settings.html".to_string(),
    };
    let lang = i18n::resolve(app.state::<AppState>().settings.recover().language);
    match WebviewWindowBuilder::new(app, "settings", WebviewUrl::App(url.into()))
        .title(i18n::text(lang, Msg::SettingsWindowTitle))
        .inner_size(440.0, 600.0)
        .min_inner_size(380.0, 460.0)
        .resizable(true)
        .visible(true)
        .build()
    {
        Ok(win) => {
            // プレビューは設定画面の付属物なので、設定画面と一緒に閉じる
            let app_handle = app.clone();
            win.on_window_event(move |event| {
                if let tauri::WindowEvent::Destroyed = event {
                    if let Some(preview) = app_handle.get_webview_window(NOTE_PREVIEW_LABEL) {
                        let _ = preview.close();
                    }
                }
            });
        }
        Err(e) => log::error!("open settings window error: {}", e),
    }
}

/// 設定画面で選んでいる見た目のプレビューに使うウィンドウのラベル。
/// `note-` で始めないので、付箋としては保存も基準選びもされない
pub(crate) const NOTE_PREVIEW_LABEL: &str = "settings-preview";

/// 付箋が `zoom`・`color`・`opacity` でどう見えるかを、付箋と同じ大きさのウィンドウで見せる。
/// 既に開いていれば中身だけ差し替える。位置は設定画面の左右（`preview_position`）。
/// `hold` が true の間（スライダーを操作中）は、プレビューはフェードアウトしない
pub(crate) fn show_note_preview(app: &AppHandle, zoom: u32, color: &str, opacity: u32, hold: bool) {
    let zoom = clamp_zoom(zoom);
    let opacity = clamp_opacity(opacity);
    // ランダムは開くたびに色が変わって見本にならないので、先頭の色で見せる
    let color = if is_valid_color_key(color) {
        color
    } else {
        COLOR_DEFS[0].key
    };
    if let Some(win) = app.get_webview_window(NOTE_PREVIEW_LABEL) {
        let _ = win.emit_to(
            NOTE_PREVIEW_LABEL,
            "note-preview-update",
            serde_json::json!({ "zoom": zoom, "color": color, "opacity": opacity, "hold": hold }),
        );
        return;
    }
    let windows = window_snapshots(app);
    let (x, y) = match windows.iter().find(|w| w.label == "settings") {
        Some(settings) => preview_position(
            &Anchor::new(settings, false),
            DEFAULT_SIZE,
            &work_area_rects(app),
        ),
        None => DEFAULT_POSITION,
    };
    let (x, y) = clamp_to_screen(app, x, y);
    let url = format!(
        "note.html?preview=1&zoom={zoom}&color={color}&opacity={opacity}&hold={}",
        u8::from(hold)
    );
    match WebviewWindowBuilder::new(app, NOTE_PREVIEW_LABEL, WebviewUrl::App(url.into()))
        .title("")
        .inner_size(DEFAULT_SIZE.0, DEFAULT_SIZE.1)
        .resizable(false)
        .position(x, y)
        .decorations(false)
        .transparent(true)
        // 設定画面からフォーカスを奪わず、クリックも受けない。見るためだけのウィンドウ
        .focused(false)
        .visible(true)
        .build()
    {
        Ok(win) => {
            let _ = win.set_ignore_cursor_events(true);
        }
        Err(e) => log::error!("open note preview window error: {}", e),
    }
}

pub(crate) fn open_trash_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("trash") {
        let _ = win.set_focus();
        return;
    }
    let lang = i18n::resolve(app.state::<AppState>().settings.recover().language);
    if let Err(e) = WebviewWindowBuilder::new(app, "trash", WebviewUrl::App("trash.html".into()))
        .title(i18n::text(lang, Msg::TrashWindowTitle))
        .inner_size(360.0, 480.0)
        .min_inner_size(300.0, 300.0)
        .resizable(true)
        .visible(true)
        .build()
    {
        log::error!("open trash window error: {}", e);
    }
}

// ── Reopen Notes (Dock/Alfred Reopen, Single-Instance Relaunch) ──────

/// Show every note window, recreating any that were closed. If there are no
/// notes at all, create one so reopening the app is never a no-op.
pub(crate) fn reopen_notes(app: &AppHandle) {
    let state: State<AppState> = app.state();
    // Read the count into a binding so the lock is released before
    // create_note_with_window takes it again.
    let is_empty = state.notes.recover().is_empty();
    if is_empty {
        let note = create_note_with_window(app, &state, None);
        if let Some(win) = app.get_webview_window(&format!("note-{}", note.id)) {
            let _ = win.set_focus();
        }
        return;
    }
    mark_app_driven_focus(app);
    let notes = state.notes.recover();
    for note in notes.iter() {
        if let Some(win) = app.get_webview_window(&format!("note-{}", note.id)) {
            let _ = win.show();
            let _ = win.set_focus();
        } else {
            // Window was closed (e.g. via ⌘W) — recreate it
            open_note_window(app, note);
        }
    }
}

/// Gather every note in one place. With an anchor note (`anchor_label`, the
/// note whose context menu was used; else the focused note; else the note last
/// focused, as when chosen from the menu bar icon), the others gather
/// around it on its monitor (see `arrange_around`); without one, they line up
/// from the top-left of the primary monitor (see `arrange_positions`). Notes
/// whose window was closed (⌘W) are reopened and arranged with the rest.
pub(crate) fn arrange_notes(app: &AppHandle, anchor_label: Option<&str>) {
    let state: State<AppState> = app.state();
    // Pick the monitor before reopening closed windows: a reopened window
    // takes focus and would otherwise decide the monitor instead
    let monitors = work_area_rects(app);
    let windows = window_snapshots(app);
    let last_focused = state.last_focused_note.recover().clone();
    // An explicit label always names a live window (the context menu's note);
    // if it ever didn't, the last focused note is the next best guess
    let focused = pick_anchor(&windows, anchor_label)
        .or_else(|| pick_anchor(&windows, last_focused.as_deref()))
        .map(|w| w.label.clone());
    log::info!(
        "arrange notes: anchor={:?} (explicit={:?}, last_focused={:?})",
        focused,
        anchor_label,
        last_focused
    );
    let focused = focused.and_then(|label| windows.into_iter().find(|w| w.label == label));
    let monitor = focused
        .as_ref()
        .and_then(|w| nearest_monitor(&Anchor::new(w, false), &monitors).copied())
        .or_else(|| primary_work_area(app));
    let Some(monitor) = monitor else {
        log::error!("arrange notes: no monitor found");
        return;
    };
    let notes: Vec<Note> = state.notes.recover().clone();
    mark_app_driven_focus(app);
    for note in &notes {
        if app
            .get_webview_window(&format!("note-{}", note.id))
            .is_none()
        {
            open_note_window(app, note);
        }
    }
    let mut windows: Vec<WindowSnapshot> = window_snapshots(app)
        .into_iter()
        .filter(WindowSnapshot::is_note)
        .collect();
    // webview_windows() has no stable order: sort so notes at the same spot
    // are arranged the same way every time
    windows.sort_by(|a, b| a.label.cmp(&b.label));
    let rects = note_rects(&windows);
    let focus_index = focused.and_then(|f| windows.iter().position(|w| w.label == f.label));
    // (index into windows, position)
    let placements: Vec<(usize, (f64, f64))> = match focus_index {
        Some(focus) => arrange_around(&rects, focus, &monitor)
            .into_iter()
            .enumerate()
            .filter(|&(i, _)| i != focus)
            .collect(),
        None => {
            let order = arrange_order(&rects);
            let sizes: Vec<(f64, f64)> = order.iter().map(|&i| (rects[i].w, rects[i].h)).collect();
            order
                .into_iter()
                .zip(arrange_positions(&sizes, &monitor))
                .collect()
        }
    };

    let mut moved: Vec<(String, f64, f64)> = Vec::new();
    let mut moves: Vec<NoteMove> = Vec::new();
    for (i, (x, y)) in placements {
        let label = &windows[i].label;
        if let Some(win) = app.get_webview_window(label) {
            if let Some(id) = label.strip_prefix("note-") {
                moved.push((id.to_string(), x, y));
            }
            moves.push(NoteMove {
                win,
                from: (rects[i].x, rects[i].y),
                to: (x, y),
            });
        }
    }
    animate_moves(moves);
    // The windows also save their geometry on move, but with a debounce: save
    // here too so the arrangement survives a quit right after it
    let snapshot = {
        let mut notes = state.notes.recover();
        for (id, x, y) in &moved {
            if let Some(n) = notes.iter_mut().find(|n| &n.id == id) {
                (n.x, n.y) = (*x, *y);
            }
        }
        notes.clone()
    };
    if let Err(e) = save_notes(&state, &snapshot) {
        log::error!("save notes error: {}", e);
    }
}

// ── 整列の移動 ──────────────────────────────────────────

/// 付箋を整列するとき、元の位置から整列先まで動かす長さ。
const ARRANGE_MOVE_MS: u64 = 200;
/// 移動中に位置を刻む間隔（約 60fps）。
const ARRANGE_FRAME: Duration = Duration::from_millis(16);
/// 整列を続けて選んだとき、前の移動を止めるための通し番号。
static ARRANGE_GENERATION: AtomicU64 = AtomicU64::new(0);

/// 整列の移動を始めて `elapsed_ms` たったとき、出発点から整列先までの何割まで進んでいるか
/// （0.0〜1.0）。最初は速く、最後はゆっくり止まる（ease-out cubic）。
pub(crate) fn move_progress(elapsed_ms: u64, duration_ms: u64) -> f64 {
    if duration_ms == 0 || elapsed_ms >= duration_ms {
        return 1.0;
    }
    let t = elapsed_ms as f64 / duration_ms as f64;
    1.0 - (1.0 - t).powi(3)
}

/// `from` から `to` へ `k` 割進んだ位置。
pub(crate) fn lerp_point(from: (f64, f64), to: (f64, f64), k: f64) -> (f64, f64) {
    (from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k)
}

/// 整列で動かす付箋 1 枚分。位置は論理座標。
struct NoteMove {
    win: tauri::WebviewWindow,
    from: (f64, f64),
    to: (f64, f64),
}

/// 付箋を元の位置から整列先まで、`ARRANGE_MOVE_MS` かけて一斉に動かす。
/// Tauri にはウィンドウを動かすアニメーションが無いので、別スレッドで位置を刻む。
/// 「視差効果を減らす」がオンなら、今までどおり一度に動かす。
/// 動かすのは位置だけ: show() はそれぞれの付箋を順にキーウィンドウにして、
/// 最後に整列した付箋にフォーカスを残してしまう
fn animate_moves(moves: Vec<NoteMove>) {
    let generation = ARRANGE_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    // 失敗した付箋（移動中に閉じられた等）は、以降のコマで動かさない
    let place = |m: &NoteMove, (x, y): (f64, f64)| match m
        .win
        .set_position(tauri::LogicalPosition::new(x, y))
    {
        Ok(()) => true,
        Err(e) => {
            log::error!("arrange notes: move {} failed: {}", m.win.label(), e);
            false
        }
    };
    if crate::macos_prefs::reduce_motion() {
        for m in &moves {
            place(m, m.to);
        }
        return;
    }
    let mut moves = moves;
    std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            // 次の整列が始まったら、その整列に任せる
            if ARRANGE_GENERATION.load(Ordering::SeqCst) != generation {
                return;
            }
            let elapsed = start.elapsed().as_millis() as u64;
            let k = move_progress(elapsed, ARRANGE_MOVE_MS);
            moves.retain(|m| place(m, lerp_point(m.from, m.to, k)));
            if k >= 1.0 || moves.is_empty() {
                return;
            }
            std::thread::sleep(ARRANGE_FRAME);
        }
    });
}

// ── 付箋を閉じるときの動き ──────────────────────────────

/// 付箋が消える動きの長さ（note.html の note-vanish と揃える）。
const NOTE_VANISH_MS: u64 = 150;
/// 消える動きが描き始められるまでの余裕。イベントが届いて描画されるまで数フレームかかる。
const NOTE_VANISH_MARGIN_MS: u64 = 50;

/// 付箋のウィンドウを、少し縮小しながらフェードアウトさせてから閉じる。
/// 動きは付箋側（note.js の playVanish）が `note-vanish` を受けて描き、ここでは
/// その長さだけ待ってから閉じる。見えていないウィンドウはすぐ閉じる
pub(crate) fn close_note_window(app: &AppHandle, id: &str) {
    let label = format!("note-{}", id);
    let Some(win) = app.get_webview_window(&label) else {
        return;
    };
    let visible = win.is_visible().unwrap_or(false) && !win.is_minimized().unwrap_or(false);
    if !visible || win.emit_to(&label, "note-vanish", ()).is_err() {
        let _ = win.close();
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(
            NOTE_VANISH_MS + NOTE_VANISH_MARGIN_MS,
        ));
        let _ = win.close();
    });
}

/// Logical work area of the primary monitor.
fn primary_work_area(app: &AppHandle) -> Option<Rect> {
    let m = app.primary_monitor().ok().flatten()?;
    let sf = m.scale_factor();
    let area = m.work_area();
    Some(Rect {
        x: area.position.x as f64 / sf,
        y: area.position.y as f64 / sf,
        w: area.size.width as f64 / sf,
        h: area.size.height as f64 / sf,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn single_monitor() -> Vec<Rect> {
        vec![Rect {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        }]
    }

    #[test]
    fn only_notes_the_user_creates_get_the_caret() {
        assert_eq!(note_url("a", Opening::ByUser), "note.html?id=a&new=1");
        assert_eq!(note_url("a", Opening::Existing), "note.html?id=a");
        assert_eq!(note_url("a", Opening::InBackground), "note.html?id=a");
    }

    #[test]
    fn inside_single_monitor() {
        assert_eq!(
            clamp_position(100.0, 200.0, &single_monitor(), (0.0, 0.0)),
            (100.0, 200.0)
        );
    }

    #[test]
    fn outside_single_monitor_resets_to_default() {
        assert_eq!(
            clamp_position(5000.0, 5000.0, &single_monitor(), (0.0, 0.0)),
            (DEFAULT_POSITION.0, DEFAULT_POSITION.1)
        );
    }

    #[test]
    fn negative_coords_outside_monitor() {
        assert_eq!(
            clamp_position(-100.0, -100.0, &single_monitor(), (0.0, 0.0)),
            (DEFAULT_POSITION.0, DEFAULT_POSITION.1)
        );
    }

    #[test]
    fn edge_margin_50px() {
        // At the very edge (within 50px margin) → should be clamped
        assert_eq!(
            clamp_position(1870.5, 1030.5, &single_monitor(), (0.0, 0.0)),
            (DEFAULT_POSITION.0, DEFAULT_POSITION.1)
        );
        // Just inside margin → should pass
        assert_eq!(
            clamp_position(1869.0, 1029.0, &single_monitor(), (0.0, 0.0)),
            (1869.0, 1029.0)
        );
    }

    #[test]
    fn dual_monitor_second_screen() {
        let monitors = vec![
            Rect {
                x: 0.0,
                y: 0.0,
                w: 1920.0,
                h: 1080.0,
            },
            Rect {
                x: 1920.0,
                y: 0.0,
                w: 2560.0,
                h: 1440.0,
            },
        ];
        // On second monitor
        assert_eq!(
            clamp_position(2000.0, 500.0, &monitors, (0.0, 0.0)),
            (2000.0, 500.0)
        );
    }

    #[test]
    fn outside_all_monitors_uses_primary_origin() {
        let monitors = vec![Rect {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        }];
        assert_eq!(
            clamp_position(9999.0, 9999.0, &monitors, (100.0, 50.0)),
            (100.0 + DEFAULT_POSITION.0, 50.0 + DEFAULT_POSITION.1)
        );
    }

    // ── New note placement ──

    const NOTE_SIZE: (f64, f64) = (280.0, 320.0);

    fn snapshot(label: &str, focused: bool, position: (i32, i32), sf: f64) -> WindowSnapshot {
        WindowSnapshot {
            label: label.to_string(),
            focused,
            position,
            size: ((NOTE_SIZE.0 * sf) as u32, (NOTE_SIZE.1 * sf) as u32),
            scale_factor: sf,
        }
    }

    fn picked<'a>(windows: &'a [WindowSnapshot], label: Option<&str>) -> Option<&'a str> {
        pick_anchor(windows, label).map(|w| w.label.as_str())
    }

    fn anchor(x: f64, y: f64, empty: bool) -> Anchor {
        Anchor {
            x,
            y,
            w: NOTE_SIZE.0,
            h: NOTE_SIZE.1,
            empty,
        }
    }

    fn dual_monitors() -> Vec<Rect> {
        vec![
            Rect {
                x: 0.0,
                y: 0.0,
                w: 1920.0,
                h: 1080.0,
            },
            Rect {
                x: 1920.0,
                y: 0.0,
                w: 2560.0,
                h: 1440.0,
            },
        ]
    }

    #[test]
    fn anchor_is_focused_note() {
        let windows = [
            snapshot("note-a", false, (100, 100), 1.0),
            snapshot("note-b", true, (1000, 600), 1.0),
        ];
        assert_eq!(picked(&windows, None), Some("note-b"));
    }

    #[test]
    fn anchor_is_converted_to_logical_coords() {
        let a = Anchor::new(&snapshot("note-a", true, (1000, 600), 2.0), false);
        assert_eq!(
            (a.x, a.y, a.w, a.h),
            (500.0, 300.0, NOTE_SIZE.0, NOTE_SIZE.1)
        );
    }

    #[test]
    fn anchor_ignores_focused_settings_and_trash() {
        let windows = [
            snapshot("settings", true, (0, 0), 1.0),
            snapshot("trash", true, (0, 0), 1.0),
            snapshot("note-a", false, (100, 100), 1.0),
        ];
        assert_eq!(picked(&windows, None), None);
    }

    #[test]
    fn explicit_anchor_wins_over_focused_note() {
        // Right-clicking an unfocused note doesn't make it key on macOS
        let windows = [
            snapshot("note-a", true, (100, 100), 1.0),
            snapshot("note-b", false, (800, 400), 1.0),
        ];
        assert_eq!(picked(&windows, Some("note-b")), Some("note-b"));
    }

    #[test]
    fn new_note_right_of_anchor_with_content() {
        let a = anchor(500.0, 300.0, false);
        assert_eq!(
            new_note_position(Some(&a), NOTE_SIZE, &dual_monitors(), &[], 3),
            (500.0 + NOTE_SIZE.0 + BESIDE_GAP, 300.0)
        );
    }

    #[test]
    fn new_note_left_of_anchor_at_right_edge() {
        let a = anchor(1920.0 - NOTE_SIZE.0, 300.0, false);
        assert_eq!(
            new_note_position(Some(&a), NOTE_SIZE, &single_monitor(), &[], 3),
            (a.x - NOTE_SIZE.0 - BESIDE_GAP, 300.0)
        );
    }

    #[test]
    fn new_note_below_anchor_when_no_room_on_either_side() {
        let a = Anchor {
            w: 1500.0,
            ..anchor(200.0, 300.0, false)
        };
        assert_eq!(
            new_note_position(Some(&a), NOTE_SIZE, &single_monitor(), &[], 3),
            (200.0, 300.0 + NOTE_SIZE.1 + BESIDE_GAP)
        );
    }

    #[test]
    fn new_note_beside_anchor_near_bottom_is_lifted_into_monitor() {
        let a = anchor(500.0, 1000.0, false);
        assert_eq!(
            new_note_position(Some(&a), NOTE_SIZE, &single_monitor(), &[], 3),
            (500.0 + NOTE_SIZE.0 + BESIDE_GAP, 1080.0 - NOTE_SIZE.1)
        );
    }

    fn note_at(x: f64, y: f64) -> Rect {
        Rect {
            x,
            y,
            w: NOTE_SIZE.0,
            h: NOTE_SIZE.1,
        }
    }

    const RIGHT_OF_800: f64 = 800.0 + NOTE_SIZE.0 + BESIDE_GAP;
    const LEFT_OF_800: f64 = 800.0 - NOTE_SIZE.0 - BESIDE_GAP;

    #[test]
    fn note_rects_excludes_settings_and_trash() {
        let windows = [
            snapshot("settings", true, (0, 0), 1.0),
            snapshot("note-a", false, (100, 200), 2.0),
        ];
        let rects = note_rects(&windows);
        assert_eq!(rects.len(), 1);
        assert_eq!((rects[0].x, rects[0].y), (50.0, 100.0));
    }

    #[test]
    fn anchor_is_empty_looks_up_note_by_window_label() {
        let mut written = Note::new("yellow");
        written.content = "todo".into();
        let mut blank = Note::new("yellow");
        blank.content = " \n".into();
        let label = |n: &Note| format!("note-{}", n.id);
        let notes = [written.clone(), blank.clone()];
        assert!(!anchor_is_empty(&notes, &label(&written)));
        assert!(anchor_is_empty(&notes, &label(&blank)));
        assert!(anchor_is_empty(&notes, "note-unknown"));
    }

    #[test]
    fn explicit_anchor_that_is_not_a_note_window_gives_no_anchor() {
        // Does not fall back to the focused note
        let windows = [
            snapshot("note-a", true, (100, 100), 1.0),
            snapshot("trash", false, (800, 400), 1.0),
        ];
        assert_eq!(picked(&windows, Some("trash")), None);
        assert_eq!(picked(&windows, Some("note-missing")), None);
    }

    #[test]
    fn new_note_from_empty_anchor_at_top_left_edge_stays_on_monitor() {
        // Anchor partly off the top-left corner
        let a = anchor(-50.0, -40.0, true);
        assert_eq!(
            new_note_position(Some(&a), NOTE_SIZE, &single_monitor(), &[], 3),
            (0.0, 0.0)
        );
    }

    #[test]
    fn new_note_skips_right_spot_taken_by_another_note() {
        let a = anchor(800.0, 300.0, false);
        let notes = [note_at(RIGHT_OF_800, 300.0)];
        assert_eq!(
            new_note_position(Some(&a), NOTE_SIZE, &single_monitor(), &notes, 3),
            (LEFT_OF_800, 300.0)
        );
    }

    /// 設定ウィンドウ（440×600）を基準にした Anchor
    fn settings_at(x: f64, y: f64) -> Anchor {
        Anchor {
            w: 440.0,
            h: 600.0,
            ..anchor(x, y, false)
        }
    }

    #[test]
    fn preview_goes_right_of_settings() {
        let a = settings_at(500.0, 200.0);
        assert_eq!(
            preview_position(&a, NOTE_SIZE, &single_monitor()),
            (500.0 + 440.0 + BESIDE_GAP, 200.0)
        );
    }

    #[test]
    fn preview_goes_left_when_right_does_not_fit() {
        let a = settings_at(1920.0 - 440.0, 200.0);
        assert_eq!(
            preview_position(&a, NOTE_SIZE, &single_monitor()),
            (a.x - NOTE_SIZE.0 - BESIDE_GAP, 200.0)
        );
    }

    #[test]
    fn preview_never_goes_below_and_covers_settings_when_neither_side_fits() {
        let a = Anchor {
            w: 1500.0,
            ..settings_at(200.0, 200.0)
        };
        // 新しい付箋なら下に出る配置でも、右端に寄せて設定ウィンドウに重ねる
        assert_eq!(
            preview_position(&a, NOTE_SIZE, &single_monitor()),
            (1920.0 - NOTE_SIZE.0, 200.0)
        );
    }

    #[test]
    fn preview_beside_settings_near_bottom_is_lifted_into_monitor() {
        let a = settings_at(500.0, 900.0);
        assert_eq!(
            preview_position(&a, NOTE_SIZE, &single_monitor()),
            (500.0 + 440.0 + BESIDE_GAP, 1080.0 - NOTE_SIZE.1)
        );
    }

    #[test]
    fn new_note_goes_below_when_both_sides_are_taken() {
        let a = anchor(800.0, 300.0, false);
        let notes = [note_at(RIGHT_OF_800, 300.0), note_at(LEFT_OF_800, 300.0)];
        assert_eq!(
            new_note_position(Some(&a), NOTE_SIZE, &single_monitor(), &notes, 3),
            (800.0, 300.0 + NOTE_SIZE.1 + BESIDE_GAP)
        );
    }

    #[test]
    fn new_note_goes_above_when_sides_are_taken_and_below_does_not_fit() {
        let a = anchor(800.0, 700.0, false);
        let notes = [note_at(RIGHT_OF_800, 700.0), note_at(LEFT_OF_800, 700.0)];
        assert_eq!(
            new_note_position(Some(&a), NOTE_SIZE, &single_monitor(), &notes, 3),
            (800.0, 700.0 - NOTE_SIZE.1 - BESIDE_GAP)
        );
    }

    #[test]
    fn new_note_covers_right_spot_when_every_spot_is_taken() {
        let a = anchor(800.0, 300.0, false);
        let notes = [
            note_at(RIGHT_OF_800, 300.0),
            note_at(LEFT_OF_800, 300.0),
            note_at(800.0, 300.0 + NOTE_SIZE.1 + BESIDE_GAP),
        ];
        assert_eq!(
            new_note_position(Some(&a), NOTE_SIZE, &single_monitor(), &notes, 3),
            (RIGHT_OF_800, 300.0)
        );
    }

    #[test]
    fn new_note_cascades_when_nothing_fits_beside_anchor() {
        let a = Anchor {
            w: 1900.0,
            h: 1000.0,
            ..anchor(0.0, 0.0, false)
        };
        assert_eq!(
            new_note_position(Some(&a), NOTE_SIZE, &single_monitor(), &[], 3),
            (CASCADE_STEP, CASCADE_STEP)
        );
    }

    #[test]
    fn new_note_cascades_from_empty_anchor() {
        // Lets the user line up many blank notes before writing them
        let a = anchor(500.0, 300.0, true);
        assert_eq!(
            new_note_position(Some(&a), NOTE_SIZE, &dual_monitors(), &[], 3),
            (500.0 + CASCADE_STEP, 300.0 + CASCADE_STEP)
        );
    }

    #[test]
    fn new_note_near_bottom_right_edge_stays_on_anchor_monitor() {
        let monitors = dual_monitors();
        // Empty anchor near the bottom-right corner of the second monitor
        let a = anchor(4300.0, 1300.0, true);
        let (x, y) = new_note_position(Some(&a), NOTE_SIZE, &monitors, &[], 3);
        assert_eq!(
            (x, y),
            (1920.0 + 2560.0 - NOTE_SIZE.0, 1440.0 - NOTE_SIZE.1)
        );
        // Must not be sent back to the default position by clamp_position
        assert_eq!(clamp_position(x, y, &monitors, (0.0, 0.0)), (x, y));
    }

    #[test]
    fn new_note_does_not_cover_anchor_at_bottom_right_limit() {
        // Anchor already pushed to the limit (e.g. after repeated ⌘N):
        // going down-right would land exactly on it, so go up-left instead
        let a = anchor(1920.0 + 2560.0 - NOTE_SIZE.0, 1440.0 - NOTE_SIZE.1, true);
        assert_eq!(
            new_note_position(Some(&a), NOTE_SIZE, &dual_monitors(), &[], 3),
            (a.x - CASCADE_STEP, a.y - CASCADE_STEP)
        );
    }

    #[test]
    fn new_note_with_anchor_off_left_edge_uses_nearest_monitor() {
        let monitors = dual_monitors();
        let a = anchor(-100.0, 300.0, false);
        let (x, y) = new_note_position(Some(&a), NOTE_SIZE, &monitors, &[], 3);
        assert_eq!((x, y), (-100.0 + NOTE_SIZE.0 + BESIDE_GAP, 300.0));
        assert_eq!(clamp_position(x, y, &monitors, (0.0, 0.0)), (x, y));
    }

    #[test]
    fn new_note_without_anchor_cascades_from_default() {
        assert_eq!(
            new_note_position(None, NOTE_SIZE, &dual_monitors(), &[], 2),
            (
                DEFAULT_POSITION.0 + 2.0 * CASCADE_STEP,
                DEFAULT_POSITION.1 + 2.0 * CASCADE_STEP
            )
        );
        // Wraps back to the default position every 20 notes
        assert_eq!(
            new_note_position(None, NOTE_SIZE, &dual_monitors(), &[], 20),
            DEFAULT_POSITION
        );
    }

    #[test]
    fn empty_monitors_returns_default() {
        assert_eq!(
            clamp_position(500.0, 500.0, &[], (0.0, 0.0)),
            (DEFAULT_POSITION.0, DEFAULT_POSITION.1)
        );
    }

    // ── arrange ──

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn arrange_order_is_top_to_bottom_then_left_to_right() {
        let rects = [
            rect(500.0, 300.0, 10.0, 10.0),
            rect(900.0, 100.0, 10.0, 10.0),
            rect(100.0, 300.0, 10.0, 10.0),
            rect(100.0, 100.0, 10.0, 10.0),
        ];
        assert_eq!(arrange_order(&rects), vec![3, 1, 2, 0]);
    }

    #[test]
    fn arrange_lines_notes_up_from_top_left_with_gaps() {
        let m = rect(0.0, 25.0, 1000.0, 800.0);
        let sizes = [(300.0, 200.0), (300.0, 250.0), (300.0, 200.0)];
        assert_eq!(
            arrange_positions(&sizes, &m),
            vec![(10.0, 35.0), (320.0, 35.0), (630.0, 35.0)]
        );
    }

    #[test]
    fn arrange_wraps_to_next_row_below_tallest_note() {
        let m = rect(0.0, 0.0, 700.0, 800.0);
        let sizes = [(300.0, 200.0), (300.0, 250.0), (300.0, 200.0)];
        assert_eq!(
            arrange_positions(&sizes, &m),
            vec![(10.0, 10.0), (320.0, 10.0), (10.0, 270.0)]
        );
    }

    #[test]
    fn arrange_starts_shifted_layer_when_monitor_is_full() {
        let m = rect(0.0, 0.0, 650.0, 450.0);
        let sizes = [(300.0, 200.0); 5];
        assert_eq!(
            arrange_positions(&sizes, &m),
            vec![
                (10.0, 10.0),
                (320.0, 10.0),
                (10.0, 220.0),
                (320.0, 220.0),
                (40.0, 40.0),
            ]
        );
    }

    #[test]
    fn arrange_keeps_oversized_note_inside_monitor() {
        let m = rect(100.0, 0.0, 400.0, 300.0);
        let sizes = [(600.0, 500.0), (200.0, 100.0)];
        assert_eq!(
            arrange_positions(&sizes, &m),
            vec![(100.0, 0.0), (140.0, 40.0)]
        );
    }

    #[test]
    fn arrange_on_secondary_monitor_uses_its_origin() {
        let m = rect(-1440.0, -200.0, 1440.0, 900.0);
        let sizes = [(300.0, 200.0)];
        assert_eq!(arrange_positions(&sizes, &m), vec![(-1430.0, -190.0)]);
    }

    fn assert_apart_and_inside(rects: &[Rect], positions: &[(f64, f64)], m: &Rect) {
        let placed: Vec<Rect> = rects
            .iter()
            .zip(positions)
            .map(|(r, &(x, y))| rect(x, y, r.w, r.h))
            .collect();
        for (i, a) in placed.iter().enumerate() {
            assert!(
                a.x >= m.x && a.y >= m.y && a.x + a.w <= m.x + m.w && a.y + a.h <= m.y + m.h,
                "note {i} at ({}, {}) is outside the monitor",
                a.x,
                a.y
            );
            for (j, b) in placed.iter().enumerate().skip(i + 1) {
                assert!(!too_close(a, b), "notes {i} and {j} overlap");
            }
        }
    }

    #[test]
    fn around_keeps_focused_note_and_others_on_their_side() {
        let m = rect(0.0, 25.0, 1440.0, 800.0);
        let rects = [
            rect(1200.0, 600.0, 300.0, 200.0),
            rect(500.0, 300.0, 300.0, 200.0),
            rect(100.0, 100.0, 300.0, 200.0),
        ];
        let positions = arrange_around(&rects, 1, &m);
        assert_eq!(positions[1], (500.0, 300.0));
        // Both go above or below, the nearer gap; each keeps its own side
        assert_eq!(positions[2], (500.0, 90.0));
        assert_eq!(positions[0], (500.0, 510.0));
    }

    #[test]
    fn around_grows_toward_free_side_at_monitor_edge() {
        let m = rect(0.0, 0.0, 1440.0, 900.0);
        let rects = [
            rect(1140.0, 0.0, 300.0, 200.0),
            rect(200.0, 600.0, 300.0, 200.0),
        ];
        let positions = arrange_around(&rects, 0, &m);
        assert_eq!(positions[0], (1140.0, 0.0));
        assert_eq!(positions[1], (1140.0, 210.0));
    }

    #[test]
    fn around_never_overlaps_while_notes_fit() {
        let m = rect(1440.0, 25.0, 1440.0, 875.0);
        let rects: Vec<Rect> = (0..9)
            .map(|i| {
                let f = i as f64;
                rect(
                    1500.0 + f * 137.0,
                    40.0 + (f * 71.0) % 600.0,
                    200.0 + f * 15.0,
                    150.0 + f * 10.0,
                )
            })
            .collect();
        let positions = arrange_around(&rects, 4, &m);
        assert_eq!(positions[4], (rects[4].x, rects[4].y));
        assert_apart_and_inside(&rects, &positions, &m);
    }

    #[test]
    fn around_falls_back_to_grid_on_focused_note_when_packing_fails() {
        // 4 x 3 cells of 310 x 210 fit; the focused note sits at the right edge
        let m = rect(0.0, 25.0, 1440.0, 800.0);
        let rects: Vec<Rect> = (0..12)
            .map(|i| {
                rect(
                    60.0 + (i % 6) as f64 * 200.0,
                    60.0 + (i / 6) as f64 * 300.0,
                    300.0,
                    200.0,
                )
            })
            .chain([rect(1130.0, 325.0, 300.0, 200.0)])
            .collect();
        let focus = 12;
        let positions = arrange_around(&rects, focus, &m);
        assert_eq!(positions[focus], (1130.0, 325.0));
        let mut others: Vec<(f64, f64)> = (0..focus).map(|i| positions[i]).collect();
        others.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut expected: Vec<(f64, f64)> = [200.0, 510.0, 820.0, 1130.0]
            .into_iter()
            .flat_map(|x| [115.0, 325.0, 535.0].map(|y| (x, y)))
            .filter(|&c| c != (1130.0, 325.0))
            // Pushed back inside the monitor from (1160, 355)
            .chain([(1140.0, 355.0)])
            .collect();
        expected.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        assert_eq!(others, expected);
    }

    #[test]
    fn around_with_one_large_note_keeps_packing_over_coarse_grid() {
        // One big note makes grid cells huge; packing must not be thrown away
        let m = rect(0.0, 0.0, 1440.0, 875.0);
        let mut rects = vec![rect(400.0, 300.0, 600.0, 400.0)];
        rects.extend(
            (0..20).map(|i| rect((i % 7) as f64 * 200.0, (i / 7) as f64 * 280.0, 200.0, 150.0)),
        );
        let positions = arrange_around(&rects, 0, &m);
        assert_eq!(positions[0], (400.0, 300.0));
        // Packing leaves one note without a spot; a grid of 610 x 410 cells
        // would have stacked 17 of them
        let placed: Vec<Rect> = rects
            .iter()
            .zip(&positions)
            .map(|(r, &(x, y))| rect(x, y, r.w, r.h))
            .collect();
        let crowded = (1..placed.len())
            .filter(|&i| (0..placed.len()).any(|j| j != i && too_close(&placed[i], &placed[j])))
            .count();
        assert_eq!(crowded, 1, "{positions:?}");
    }

    #[test]
    fn around_focused_note_partly_off_monitor_stays_and_others_fit_inside() {
        let m = rect(0.0, 0.0, 1440.0, 900.0);
        let rects = [
            rect(-100.0, 400.0, 300.0, 200.0),
            rect(900.0, 100.0, 300.0, 200.0),
            rect(900.0, 700.0, 300.0, 200.0),
        ];
        let positions = arrange_around(&rects, 0, &m);
        assert_eq!(positions[0], (-100.0, 400.0));
        for p in &positions[1..] {
            assert!(p.0 >= 0.0 && p.0 + 300.0 <= 1440.0 && p.1 >= 0.0 && p.1 + 200.0 <= 900.0);
        }
        let others: Vec<Rect> = positions[1..]
            .iter()
            .map(|&(x, y)| rect(x, y, 300.0, 200.0))
            .collect();
        assert!(!too_close(&others[0], &others[1]));
        assert!(others.iter().all(|o| !too_close(o, &rects[0])));
    }

    #[test]
    fn around_focused_note_larger_than_monitor_stacks_others_inside() {
        let m = rect(0.0, 0.0, 800.0, 600.0);
        let rects = [
            rect(0.0, 0.0, 1000.0, 700.0),
            rect(100.0, 100.0, 300.0, 200.0),
        ];
        let positions = arrange_around(&rects, 0, &m);
        assert_eq!(positions[0], (0.0, 0.0));
        assert_eq!(positions[1], (30.0, 30.0));
    }

    #[test]
    fn around_accepts_spot_a_hair_past_the_monitor_edge() {
        // The monitor's left edge lands a rounding error right of 0
        let m = rect(1e-10, 0.0, 620.0, 200.0);
        let rects = [
            rect(310.0, 0.0, 300.0, 200.0),
            rect(0.0, 100.0, 300.0, 200.0),
        ];
        let positions = arrange_around(&rects, 0, &m);
        assert!(
            positions[1].0.abs() < 1e-6 && positions[1].1 == 0.0,
            "{positions:?}"
        );
    }

    // ── 整列の移動 ────────────────────────────────────────

    #[test]
    fn move_progress_starts_at_zero_and_ends_exactly_at_one() {
        assert_eq!(move_progress(0, 200), 0.0);
        assert_eq!(move_progress(200, 200), 1.0);
        // 時間を過ぎても行き過ぎない
        assert_eq!(move_progress(350, 200), 1.0);
    }

    #[test]
    fn move_progress_slows_down_toward_the_end() {
        // ease-out: 前半で大きく進み、後半はゆっくり止まる
        let half = move_progress(100, 200);
        assert!(half > 0.8 && half < 0.9, "{half}");
        let steps: Vec<f64> = (0..=10).map(|i| move_progress(i * 20, 200)).collect();
        let deltas: Vec<f64> = steps.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(deltas.windows(2).all(|d| d[1] <= d[0]), "{deltas:?}");
    }

    #[test]
    fn move_progress_with_no_duration_jumps_to_the_end() {
        assert_eq!(move_progress(0, 0), 1.0);
    }

    #[test]
    fn lerp_point_goes_from_start_to_target() {
        assert_eq!(
            lerp_point((100.0, 50.0), (300.0, -50.0), 0.0),
            (100.0, 50.0)
        );
        assert_eq!(lerp_point((100.0, 50.0), (300.0, -50.0), 0.5), (200.0, 0.0));
        assert_eq!(
            lerp_point((100.0, 50.0), (300.0, -50.0), 1.0),
            (300.0, -50.0)
        );
    }
}
