use crate::{
    Cursor, Cx, El, Env, InlineImage, Key, KeyEvent, Mods, Pixels, Runtime, TextEdit, TextStyle,
    text_input,
};

struct DragDoc {
    edit: TextEdit,
    pressed: Vec<String>,
    changes: usize,
    hovered: Vec<Option<(String, [f32; 4])>>,
}

impl DragDoc {
    fn new() -> Self {
        let mut edit = TextEdit::new("Check ").rich();
        edit.insert_pill("img:1", "img1");
        edit.insert(" right here ");
        edit.insert_pill("live", "rec");
        Self {
            edit,
            pressed: Vec::new(),
            changes: 0,
            hovered: Vec::new(),
        }
    }
}

fn view(s: &DragDoc, _: &mut Cx<DragDoc>) -> El {
    let st = TextStyle::new(14.0, 400.0).lh(24.0);
    let img = InlineImage::new(
        Pixels::from_rgba(30, 22, vec![255; 30 * 22 * 4]),
        30.0,
        17.0,
        5.0,
    );
    text_input(&s.edit, st)
        .key("field")
        .label("Field")
        .w(360.0)
        .h(60.0)
        .px(10.0)
        .py(8.0)
        .on_edit(|s: &mut DragDoc| &mut s.edit)
        .on_input_change(|s: &mut DragDoc, _| s.changes += 1)
        .pill_inline_image(move |id| (id == "img:1").then(|| img.clone()))
        .draggable_pills(|id| id != "live")
        .on_pill_press(|s: &mut DragDoc, id, _, _| {
            s.pressed.push(id.to_owned());
            true
        })
        .on_pill_hover(|s: &mut DragDoc, id, rect, _| {
            s.hovered
                .push(id.map(|id| (id.to_owned(), rect.unwrap_or([0.0; 4]))));
        })
}

fn pill_center(rt: &Runtime<DragDoc>, id: &str) -> (f32, f32) {
    let core = rt.core();
    let fi = (0..core.tree.nodes.len())
        .find(|&i| core.tree.nodes[i].named("field"))
        .expect("field node");
    let r = core
        .paint
        .drawn
        .get(fi)
        .copied()
        .unwrap_or(core.tree.nodes[fi].target);
    let mut y = r[1] + 10.0;
    while y < r[1] + r[3] {
        let mut x = r[0] + 4.0;
        while x < r[0] + r[2] {
            if let Some(hit) = core.input_pill_hit(fi, x, y)
                && hit.id == id
            {
                return (
                    hit.rect[0] + hit.rect[2] * 0.5,
                    hit.rect[1] + hit.rect[3] * 0.5,
                );
            }
            x += 4.0;
        }
        y += 6.0;
    }
    panic!("pill {id} not found in field rect {r:?}");
}

#[test]
fn click_within_slop_fires_on_pill_press_without_moving() {
    let mut rt = Runtime::new(DragDoc::new(), view, (420.0, 120.0), Env::new(true, 1.0));
    rt.frame(0.0);
    let (px, py) = pill_center(&rt, "img:1");

    rt.pointer_move(px, py);
    rt.frame(1.0 / 60.0);
    rt.pointer_down(px, py);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.pressed.is_empty(),
        "press waits for release so drags can claim it"
    );

    rt.pointer_up(px + 1.0, py);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.pressed, vec!["img:1"]);
    assert_eq!(rt.state.edit.text, "Check img1 right here rec");
}

#[test]
fn dragging_inline_image_pill_reorders_text_and_shows_grabbing_cursor() {
    let mut rt = Runtime::new(DragDoc::new(), view, (420.0, 120.0), Env::new(true, 1.0));
    rt.frame(0.0);
    let (px, py) = pill_center(&rt, "img:1");
    let field_rect = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("field"))
        .unwrap()
        .rect;

    rt.pointer_move(px, py);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state
            .hovered
            .last()
            .and_then(|h| h.as_ref())
            .is_some_and(|(id, rect)| id == "img:1" && rect[2] >= 28.0),
        "hovering img:1 reports its id and rect: {:?}",
        rt.state.hovered
    );

    rt.pointer_down(px, py);
    rt.frame(1.0 / 60.0);
    // Drag past threshold to the far right end of the line.
    let drop_x = field_rect[0] + field_rect[2] - 12.0;
    rt.pointer_move(drop_x, py);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.cursor(), Cursor::Grabbing);
    assert_eq!(
        rt.state.hovered.last(),
        Some(&None),
        "hover clears when drag starts"
    );

    rt.pointer_up(drop_x, py);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.pressed.is_empty(),
        "drag must not fire on_pill_press"
    );
    assert_eq!(rt.state.edit.text, "Check right here rec img1");
    assert_eq!(rt.state.changes, 1);

    // Single undo restores the original order.
    rt.state.edit.undo();
    assert_eq!(rt.state.edit.text, "Check img1 right here rec");
}

#[test]
fn escape_cancels_pill_drag_and_non_draggable_pill_fires_immediately() {
    let mut rt = Runtime::new(DragDoc::new(), view, (420.0, 120.0), Env::new(true, 1.0));
    rt.frame(0.0);
    let (px, py) = pill_center(&rt, "img:1");

    rt.pointer_move(px, py);
    rt.pointer_down(px, py);
    rt.pointer_move(px + 80.0, py);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.cursor(), Cursor::Grabbing);

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    rt.pointer_up(px + 80.0, py);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.edit.text, "Check img1 right here rec",
        "Escape cancels without moving"
    );

    // Non-draggable pill ("live") still fires on_pill_press immediately on pointer_down.
    let (lx, ly) = pill_center(&rt, "live");
    rt.pointer_move(lx, ly);
    rt.pointer_down(lx, ly);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.pressed, vec!["live"]);
}

#[test]
fn pill_hover_fires_enter_and_leave_transitions() {
    let mut rt = Runtime::new(DragDoc::new(), view, (420.0, 120.0), Env::new(true, 1.0));
    rt.frame(0.0);
    let (px, py) = pill_center(&rt, "img:1");

    rt.pointer_move(px, py);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.hovered.len(), 1);
    assert_eq!(
        rt.state.hovered[0].as_ref().map(|(id, _)| id.as_str()),
        Some("img:1")
    );

    // Staying on the same pill does not re-emit hover transitions.
    rt.pointer_move(px + 1.0, py);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.hovered.len(), 1);

    // Leaving the window emits None.
    rt.pointer_leave();
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.hovered.len(), 2);
    assert_eq!(rt.state.hovered[1], None);
}
