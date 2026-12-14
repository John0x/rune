//! In-field drag-to-reorder and hover transitions for [`Mark::Pill`](crate::Mark::Pill) chips
//! inside a [`text_input`](crate::text_input): `El::draggable_pills` and `El::on_pill_hover`.
//!
//! State machine (`PillDragState`):
//! - `Idle` -> `Pending` on primary mouse-down over a draggable pill (does not fire `on_pill_press`
//!   yet or start text selection).
//! - `Pending` -> `Idle` on mouse-up within `DRAG_THRESHOLD` (queues `Action::PillClick`, which
//!   invokes `on_pill_press` or falls back to caret placement).
//! - `Pending` -> `Dragging` once pointer movement crosses `DRAG_THRESHOLD` (dims source pill,
//!   floats a ghost preview, tracks the live drop-caret bar).
//! - `Dragging` -> `Idle` on mouse-up (queues `Action::PillMove` if dropped on a valid target in
//!   the field) or on Escape / cancel / unmount.

use std::ops::Range;

use super::links::origin;
use super::selectable::Unit;
use super::*;
use crate::runtime::paint::build::drag_preview::PreparedDragPreview;

/// Padding around the text field's border box where a pill drag still tracks a drop target.
const FIELD_DROP_MARGIN: f32 = 28.0;
/// Ghost offset from pointer while dragging a pill.
const PILL_GHOST_OFFSET: [f32; 2] = [10.0, -14.0];

/// A pill chip hit inside a `text_input`.
#[derive(Clone, Debug)]
pub(in crate::runtime) struct PillHit {
    pub(in crate::runtime) id: String,
    pub(in crate::runtime) model_range: Range<usize>,
    pub(in crate::runtime) display_range: Range<usize>,
    pub(in crate::runtime) label: String,
    /// Drawn pill box `[left, top, width, height]` in window points.
    pub(in crate::runtime) rect: [f32; 4],
}

/// Explicit state machine for dragging a pill inside a `text_input`.
#[derive(Clone, Debug, Default)]
pub(in crate::runtime) enum PillDragState {
    #[default]
    Idle,
    /// Primary press landed on a draggable pill; waiting for click release or drag past slop.
    Pending {
        path: String,
        pill_id: String,
        model_range: Range<usize>,
        display_range: Range<usize>,
        label: String,
        origin: (f32, f32),
    },
    /// Actively dragging a pill inside `path`.
    Dragging {
        path: String,
        model_range: Range<usize>,
        display_range: Range<usize>,
        pointer: (f32, f32),
        target: Option<(usize, parley::Affinity)>,
        in_field: bool,
    },
}

/// Owned pill-drag state and cached floating ghost preview on [`super::caret::TextInputState`].
#[derive(Default)]
pub(in crate::runtime) struct PillDrag {
    state: PillDragState,
    preview: Option<PreparedDragPreview>,
}

impl PillDrag {
    pub(in crate::runtime) fn is_active(&self) -> bool {
        !matches!(self.state, PillDragState::Idle)
    }

    pub(in crate::runtime) fn is_dragging(&self) -> bool {
        matches!(self.state, PillDragState::Dragging { .. })
    }
}

/// Currently hovered pill reported to a `text_input`'s `El::on_pill_hover` handler.
struct HoveredPill {
    path: String,
    node_id: NodeId,
    pill_id: String,
    handler: crate::el::PillHoverFn,
}

/// Owned `El::on_pill_hover` tracking on [`super::caret::TextInputState`].
#[derive(Default)]
pub(in crate::runtime) struct PillHoverState {
    current: Option<Box<HoveredPill>>,
    gone: Vec<(String, crate::el::PillHoverFn)>,
}

impl PillHoverState {
    fn push_gone(&mut self, path: String, f: crate::el::PillHoverFn) {
        self.gone.push((path, f));
    }

    pub(in crate::runtime) fn take_gone(&mut self, path: &str) -> Option<crate::el::PillHoverFn> {
        let pos = self.gone.iter().position(|(p, _)| p == path)?;
        Some(self.gone.remove(pos).1)
    }
}

impl RuntimeCore {
    /// Returns the pill chip under window point `(x, y)` in text field `i`, with its id, model
    /// range, display range, label, and drawn window-point rect `[left, top, width, height]`.
    pub(in crate::runtime) fn input_pill_hit(&self, i: usize, x: f32, y: f32) -> Option<PillHit> {
        let n = &self.tree.nodes[i];
        let input = n.input.as_deref()?;
        if input.edit.is_secure() || input.edit.preedit().is_some() {
            return None;
        }
        let pills = input.edit.display_pills();
        if pills.is_empty() {
            return None;
        }
        let z = self.paint.drawn_scale.get(i).copied().unwrap_or(1.0);
        let scroll_x = if input.single_line {
            self.edit.input_scroll.get(&n.path).copied().unwrap_or(0.0) * z
        } else {
            0.0
        };
        let (k, rect_xy) = self.replaced_pill_box_at(i, x, y, scroll_x).or_else(|| {
            let k = self.span_at(i, x, y, scroll_x, pills.iter().map(|&(s, e, _)| (s, e)))?;
            let (s, e, _) = pills[k];
            let (node_rect, ux, uy) = self.unturned_box_and_point(i, x, y);
            let boxes = self.span_boxes_indexed(n, node_rect, z, std::iter::once((k, s, e)));
            let hit_box = boxes
                .iter()
                .map(|&(_, r)| [r[0] - scroll_x, r[1], r[2] - scroll_x, r[3]])
                .find(|&r| contains(r, ux, uy))
                .or_else(|| {
                    boxes
                        .first()
                        .map(|&(_, r)| [r[0] - scroll_x, r[1], r[2] - scroll_x, r[3]])
                })?;
            Some((k, hit_box))
        })?;
        let &(ds, de, id) = pills.get(k)?;
        let approx_start = input.edit.model_index_nearest(ds as usize);
        let model_range = input
            .edit
            .pills()
            .find(|(r, pid)| *pid == id && r.start <= approx_start && approx_start <= r.end)
            .or_else(|| input.edit.pills().nth(k).filter(|(_, pid)| *pid == id))
            .or_else(|| input.edit.pills().find(|(_, pid)| *pid == id))?
            .0;
        let label = input.edit.text.get(model_range.clone())?.to_owned();
        let rect = [
            rect_xy[0],
            rect_xy[1],
            (rect_xy[2] - rect_xy[0]).max(0.0),
            (rect_xy[3] - rect_xy[1]).max(0.0),
        ];
        Some(PillHit {
            id: id.to_owned(),
            model_range,
            display_range: ds as usize..de as usize,
            label,
            rect,
        })
    }

    /// Hit-tests `El::pill_inline_image` chips on field `i`, returning `(pill_index, [x0, y0, x1, y1])`.
    fn replaced_pill_box_at(
        &self,
        i: usize,
        x: f32,
        y: f32,
        scroll_x: f32,
    ) -> Option<(usize, [f32; 4])> {
        let n = &self.tree.nodes[i];
        let spec = n.text.as_deref()?;
        let is_replaced =
            |p: &crate::text::PillChip| p.bare.as_deref().is_some_and(|b| b.replace.is_some());
        if !spec.cold.pills.iter().any(is_replaced) {
            return None;
        }
        let laid = n.text_layout.as_ref()?;
        let (rect, ux, uy) = self.unturned_box_and_point(i, x, y);
        if !ux.is_finite() || !uy.is_finite() {
            return None;
        }
        let flow = laid.view();
        let s = self.env.scale;
        let z = self.paint.drawn_scale.get(i).copied().unwrap_or(1.0);
        let [ox, oy] = origin(n, spec, flow, rect, s, z);
        let px = s / z.max(1e-4);
        if !(px > 0.0 && px.is_finite() && ox.is_finite() && oy.is_finite()) {
            return None;
        }
        let py = (uy - oy) * px;
        let margin = (spec.style.line_px() * s * 4.0).max(128.0);
        let mut found = Vec::new();
        for piece in flow.pieces_in(py - margin, py + margin) {
            let pills_here = piece.pills(&spec.cold.pills);
            let drawn_pills = n.elided.map(|e| e.pills(&pills_here));
            let pills = drawn_pills.as_deref().unwrap_or(&pills_here);
            found.clear();
            crate::text::bare_icons(piece.layout, pills, s, [0.0, piece.y], &mut found);
            for &(k, at, size) in &found {
                if !is_replaced(&pills[k]) {
                    continue;
                }
                let r = [
                    ox + at[0] / px - scroll_x,
                    oy + at[1] / px,
                    ox + (at[0] + size[0]) / px - scroll_x,
                    oy + (at[1] + size[1]) / px,
                ];
                if contains(r, ux, uy) {
                    let orig_idx = if let Some(e) = n.elided {
                        spec.cold
                            .pills
                            .iter()
                            .enumerate()
                            .filter(|(_, p)| {
                                e.pill_range(p.start as usize, p.end as usize).is_some()
                            })
                            .nth(k)
                            .map(|(orig, _)| orig)?
                    } else if piece.is_whole() {
                        k
                    } else {
                        let start = piece.content(pills[k].start as usize) as u32;
                        spec.cold
                            .pills
                            .iter()
                            .position(|p| p.start == start && is_replaced(p))?
                    };
                    return Some((orig_idx, r));
                }
            }
        }
        None
    }

    /// Attempts to arm a pending pill drag on mouse-down inside `ji`. Returns `true` if claimed.
    pub(in crate::runtime) fn try_pill_drag_down(
        &mut self,
        ji: usize,
        (x, y): (f32, f32),
        down_at: f64,
    ) -> bool {
        if self.node_disabled(ji) || self.is_node_read_only(ji) || !self.allowed(ji) {
            return false;
        }
        let Some(draggable) = self.tree.nodes[ji]
            .input
            .as_deref()
            .and_then(|inp| inp.pill_draggable.clone())
        else {
            return false;
        };
        let Some(hit) = self.input_pill_hit(ji, x, y) else {
            return false;
        };
        if !draggable(&hit.id) {
            return false;
        }
        let path = self.tree.nodes[ji].path.clone();
        self.edit.pill_drag.state = PillDragState::Pending {
            path,
            pill_id: hit.id,
            model_range: hit.model_range,
            display_range: hit.display_range,
            label: hit.label,
            origin: (x, y),
        };
        self.edit.pill_drag.preview = None;
        self.edit.input_click.hold_without_selection();
        self.hold_input_press(ji, (x, y), down_at, false, None, 1, false);
        true
    }

    /// Advances an active or pending pill drag on pointer move. Returns `true` if consumed.
    pub(in crate::runtime) fn step_pill_drag_move(&mut self, x: f32, y: f32) -> bool {
        match &self.edit.pill_drag.state {
            PillDragState::Idle => false,
            PillDragState::Pending {
                path,
                pill_id,
                model_range,
                display_range,
                label,
                origin,
            } => {
                if !crate::drag_out::past_threshold(
                    *origin,
                    (x, y),
                    crate::drag_out::DRAG_THRESHOLD,
                ) {
                    return true;
                }
                let path = path.clone();
                let pill_id = pill_id.clone();
                let model_range = model_range.clone();
                let display_range = display_range.clone();
                let label = label.clone();
                let preview = self.build_pill_drag_preview(&path, &pill_id, &label);
                let (in_field, target) = self.pill_drag_drop_target(&path, &model_range, x, y);
                self.edit.pill_drag.preview = preview;
                self.edit.pill_drag.state = PillDragState::Dragging {
                    path,
                    model_range,
                    display_range,
                    pointer: (x, y),
                    target,
                    in_field,
                };
                self.clear_pill_hover_now();
                true
            }
            PillDragState::Dragging {
                path, model_range, ..
            } => {
                let path = path.clone();
                let model_range = model_range.clone();
                let (in_field, target) = self.pill_drag_drop_target(&path, &model_range, x, y);
                if let PillDragState::Dragging {
                    pointer,
                    target: slot,
                    in_field: inside,
                    ..
                } = &mut self.edit.pill_drag.state
                {
                    *pointer = (x, y);
                    *slot = target;
                    *inside = in_field;
                }
                true
            }
        }
    }

    /// Finishes a pending pill click or active pill drag on primary mouse-up.
    pub(in crate::runtime) fn finish_pill_drag_up(&mut self, x: f32, y: f32) -> bool {
        let state = std::mem::take(&mut self.edit.pill_drag.state);
        self.edit.pill_drag.preview = None;
        match state {
            PillDragState::Idle => false,
            PillDragState::Pending { path, pill_id, .. } => {
                self.frame
                    .queue
                    .push(Action::PillClick(path, pill_id, x, y));
                true
            }
            PillDragState::Dragging {
                path,
                model_range,
                target,
                in_field,
                ..
            } => {
                if in_field && let Some((to, _)) = target {
                    self.frame
                        .queue
                        .push(Action::PillMove(path, model_range, to));
                }
                true
            }
        }
    }

    /// Cancels any pending or active pill drag without moving the pill.
    pub(in crate::runtime) fn cancel_pill_drag(&mut self) -> bool {
        if !self.edit.pill_drag.is_active() {
            return false;
        }
        self.edit.pill_drag.state = PillDragState::Idle;
        self.edit.pill_drag.preview = None;
        true
    }

    /// Cancels a pill drag if its field unmounted, disabled, or became read-only.
    pub(in crate::runtime) fn sync_pill_drag_node(&mut self) {
        let path = match &self.edit.pill_drag.state {
            PillDragState::Idle => return,
            PillDragState::Pending { path, .. } | PillDragState::Dragging { path, .. } => {
                path.clone()
            }
        };
        let valid = self.live_index(&path).is_some_and(|i| {
            self.tree.nodes[i].input.is_some()
                && !self.node_disabled(i)
                && !self.is_node_read_only(i)
        });
        if !valid {
            self.cancel_pill_drag();
        }
    }

    /// Returns the display byte range of the pill currently being dragged inside `path`.
    pub(in crate::runtime) fn pill_drag_dimmed_range(&self, path: &str) -> Option<(usize, usize)> {
        match &self.edit.pill_drag.state {
            PillDragState::Dragging {
                path: p,
                display_range,
                ..
            } if p == path => Some((display_range.start, display_range.end)),
            _ => None,
        }
    }

    /// Returns `(model_byte, affinity)` for the live drop-caret bar when a pill drag hovers `path`.
    pub(in crate::runtime) fn pill_drag_drop_caret(
        &self,
        path: &str,
    ) -> Option<(usize, parley::Affinity)> {
        match &self.edit.pill_drag.state {
            PillDragState::Dragging {
                path: p,
                target,
                in_field: true,
                ..
            } if p == path => *target,
            _ => None,
        }
    }

    /// Cursor override while dragging a pill.
    pub(in crate::runtime) fn pill_drag_cursor(&self) -> Option<crate::el::Cursor> {
        self.edit
            .pill_drag
            .is_dragging()
            .then_some(crate::el::Cursor::Grabbing)
    }

    /// Computes `(in_field, drop_target)` for a dragged pill at window point `(x, y)`.
    fn pill_drag_drop_target(
        &self,
        path: &str,
        from: &Range<usize>,
        x: f32,
        y: f32,
    ) -> (bool, Option<(usize, parley::Affinity)>) {
        let Some(i) = self.live_index(path) else {
            return (false, None);
        };
        let n = &self.tree.nodes[i];
        let Some(inp) = n.input.as_deref() else {
            return (false, None);
        };
        let rect = self
            .paint
            .drawn
            .get(i)
            .copied()
            .unwrap_or_else(|| self.target_rect_in_window(i));
        let in_field = x >= rect[0] - FIELD_DROP_MARGIN
            && x <= rect[0] + rect[2] + FIELD_DROP_MARGIN
            && y >= rect[1] - FIELD_DROP_MARGIN
            && y <= rect[1] + rect[3] + FIELD_DROP_MARGIN;
        if !in_field {
            return (false, None);
        }
        let (Some(laid), Some([tx, ty])) = (n.text_layout.as_ref(), self.input_text_point(i, x, y))
        else {
            return (true, None);
        };
        let h = input_click::hit(
            &inp.edit,
            laid.view(),
            tx,
            ty,
            self.env.scale,
            inp.single_line,
        );
        let to = input_click::unit_at(&inp.edit, h, Unit::Char).0;
        let space_before = from.start > 0 && inp.edit.text.as_bytes()[from.start - 1] == b' ';
        let space_after = inp.edit.text.as_bytes().get(from.end) == Some(&b' ');
        let noop = (to >= from.start && to <= from.end)
            || (space_before && to + 1 == from.start)
            || (space_after && to == from.end + 1);
        if noop {
            return (true, None);
        }
        (true, Some((to, h.side)))
    }

    /// Builds the floating ghost preview for a dragged pill (its actual inline image if visual,
    /// otherwise a compact label pill).
    fn build_pill_drag_preview(
        &mut self,
        path: &str,
        pill_id: &str,
        label: &str,
    ) -> Option<PreparedDragPreview> {
        let inline_img = self
            .live_index(path)
            .and_then(|i| self.tree.nodes[i].input.as_deref())
            .and_then(|inp| inp.pill_inline_image.as_ref())
            .and_then(|f| f(pill_id));
        let Some(img) = inline_img else {
            return Some(self.build_label_drag_preview(label, Some(0.92)));
        };
        let bare = img.into_bare();
        if let (Some(pixels), Some(rep)) = (bare.image, bare.replace) {
            let w = rep.width.max(1.0);
            let h = (rep.ascent + rep.descent).max(1.0);
            let ghost = crate::el::el().size(w, h).pixels(&pixels);
            return Some(self.build_el_drag_preview(ghost, [w, h], false, 0.92));
        }
        Some(self.build_label_drag_preview(label, Some(0.92)))
    }

    /// Paints the active pill-drag ghost above the entire tree at the pointer.
    pub(in crate::runtime) fn paint_pill_drag_preview(&mut self) {
        let PillDragState::Dragging {
            pointer: (px, py), ..
        } = self.edit.pill_drag.state
        else {
            return;
        };
        let Some(mut prepared) = self.edit.pill_drag.preview.take() else {
            return;
        };
        let s = self.env.scale;
        let ox = grid(px + PILL_GHOST_OFFSET[0], s);
        let oy = grid(py + PILL_GHOST_OFFSET[1], s);
        self.paint_prepared_drag_preview(&mut prepared, [ox, oy], s);
        self.edit.pill_drag.preview = Some(prepared);
    }

    /// Dispatches `Action::PillClick`: invokes `El::on_pill_press`, falling back to caret placement
    /// when absent or returning `false`.
    pub(in crate::runtime) fn dispatch_pill_click(
        &mut self,
        app: &mut dyn AppDriver,
        path: &str,
        pill_id: &str,
        x: f32,
        y: f32,
        one: &mut Tx,
    ) -> bool {
        let Some(i) = self.node_index(path) else {
            return false;
        };
        if !self.allowed(i) || self.node_disabled(i) {
            return false;
        }
        if let Some(f) = self.tree.nodes[i]
            .input
            .as_deref()
            .and_then(|inp| inp.on_pill_press.clone())
            && f(app.states(), pill_id, crate::PointerPress { x, y }, one)
        {
            log_event!(self, "pill press {path}");
            return true;
        }
        self.place_caret(i, x, y);
        true
    }

    /// Dispatches `Action::PillMove`: moves `from` to `to` via `TextEdit::move_pill` and fires
    /// `on_change` / `on_selection_change`.
    pub(in crate::runtime) fn dispatch_pill_move(
        &mut self,
        app: &mut dyn AppDriver,
        path: &str,
        from: Range<usize>,
        to: usize,
        one: &mut Tx,
    ) -> bool {
        let Some(i) = self.node_index(path) else {
            return false;
        };
        if !self.allowed(i) || self.node_disabled(i) || self.is_node_read_only(i) {
            return false;
        }
        let (access, change, selection_change) = {
            let Some(inp) = self.tree.nodes[i].input.as_deref() else {
                return false;
            };
            (
                inp.access.clone(),
                inp.change.clone(),
                inp.selection_change.clone(),
            )
        };
        let Some(access) = access else {
            return false;
        };
        let moved = access(app.states()).move_pill(from, to).is_some();
        if !moved {
            return false;
        }
        self.set_focus(app, Some(path.to_owned()), false);
        if let Some(change) = change {
            change(app.states(), one);
        }
        if let Some(selection_change) = selection_change {
            selection_change(app.states(), one);
        }
        one.commit = one.commit.instant();
        true
    }

    /// Updates `El::on_pill_hover` state and queues `Action::PillHover` only on transitions.
    pub(in crate::runtime) fn refresh_pill_hover(&mut self, held: bool) {
        let pressing = self.pointer.any_button_down();
        let next = if self.pointer.is_touch_input()
            || self.pointer.left()
            || self.edit.pill_drag.is_dragging()
        {
            None
        } else if held {
            self.edit.pill_hover.current.as_deref().and_then(|cur| {
                let i = self.hover_live(&cur.path)?;
                if self.node_disabled(i) {
                    return None;
                }
                let n = &self.tree.nodes[i];
                if n.id != cur.node_id {
                    return None;
                }
                let handler = n.input.as_deref()?.on_pill_hover.clone()?;
                Some((i, cur.pill_id.clone(), None, handler))
            })
        } else {
            self.pointer.pos.and_then(|(x, y)| {
                let path = self.pointer.hovered.as_deref()?;
                let i = self.live_index(path)?;
                if !self.allowed(i) || self.node_disabled(i) {
                    return None;
                }
                let handler = self.tree.nodes[i].input.as_deref()?.on_pill_hover.clone()?;
                let hit = self.input_pill_hit(i, x, y)?;
                Some((i, hit.id, Some(hit.rect), handler))
            })
        };

        let same = match (&self.edit.pill_hover.current, &next) {
            (Some(cur), Some((i, id, _, _))) => {
                cur.path == self.tree.nodes[*i].path
                    && cur.node_id == self.tree.nodes[*i].id
                    && cur.pill_id == *id
            }
            (None, None) => true,
            _ => false,
        };
        if same {
            if let (Some(cur), Some((_, _, _, handler))) = (&mut self.edit.pill_hover.current, next)
            {
                cur.handler = handler;
            }
            return;
        }

        let prev = self.edit.pill_hover.current.take();
        if let Some(old) = prev
            && next
                .as_ref()
                .is_none_or(|(i, _, _, _)| old.path != self.tree.nodes[*i].path)
        {
            self.edit
                .pill_hover
                .push_gone(old.path.clone(), old.handler);
            self.frame
                .queue
                .push(Action::PillHover(old.path, None, None, pressing));
        }
        if let Some((i, id, rect, handler)) = next {
            let (new_path, new_node_id) = (self.tree.nodes[i].path.clone(), self.tree.nodes[i].id);
            self.frame.queue.push(Action::PillHover(
                new_path.clone(),
                Some(id.clone()),
                rect,
                pressing,
            ));
            self.edit.pill_hover.current = Some(Box::new(HoveredPill {
                path: new_path,
                node_id: new_node_id,
                pill_id: id,
                handler,
            }));
        }
    }

    fn clear_pill_hover_now(&mut self) {
        if let Some(old) = self.edit.pill_hover.current.take() {
            let pressing = self.pointer.any_button_down();
            self.edit
                .pill_hover
                .push_gone(old.path.clone(), old.handler);
            self.frame
                .queue
                .push(Action::PillHover(old.path, None, None, pressing));
        }
    }

    /// Fires a leave notification if a hovered-pill input node is pruned from the tree.
    pub(in crate::runtime) fn prune_pill_hover(&mut self, n: &Node) {
        if let Some(old) = self
            .edit
            .pill_hover
            .current
            .take_if(|cur| cur.node_id == n.id || cur.path == n.path)
        {
            let queued = self.frame.queue.len();
            let pressing = self.pointer.any_button_down();
            self.edit
                .pill_hover
                .push_gone(old.path.clone(), old.handler);
            self.frame
                .queue
                .push(Action::PillHover(old.path, None, None, pressing));
            self.frame.queue.observe_since(queued);
        }
    }

    /// Dispatches `Action::PillHover` to the field's `El::on_pill_hover` handler.
    pub(in crate::runtime) fn dispatch_pill_hover(
        &mut self,
        app: &mut dyn AppDriver,
        path: &str,
        id: Option<&str>,
        rect: Option<[f32; 4]>,
        one: &mut Tx,
    ) -> bool {
        let gone = id
            .is_none()
            .then(|| self.edit.pill_hover.take_gone(path))
            .flatten();
        let f = gone.or_else(|| {
            let n = self.node(path).filter(|n| !self.is_exiting(n.id))?;
            n.input.as_deref()?.on_pill_hover.clone()
        });
        let Some(f) = f else {
            return false;
        };
        (f.0)(app.states(), id, rect, one);
        true
    }
}
