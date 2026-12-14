use crate::{Block, Mark, TextEdit};

#[test]
fn move_pill_middle_to_end_and_start_tidies_spaces_with_single_undo() {
    let mut edit = TextEdit::new("Check ").rich();
    edit.insert_pill("img:1", "img1");
    edit.insert(" right here");
    assert_eq!(edit.text, "Check img1 right here");

    let range = edit.pills().next().unwrap().0;
    let moved = edit
        .move_pill(range, edit.text.len())
        .expect("moved to end");
    assert_eq!(edit.text, "Check right here img1");
    assert_eq!(&edit.text[moved.clone()], "img1");
    assert_eq!(
        edit.pills().collect::<Vec<_>>(),
        vec![(moved.clone(), "img:1")]
    );
    assert_eq!(edit.range(), (moved.end, moved.end));

    // One undo restores the original text and pill range.
    edit.undo();
    assert_eq!(edit.text, "Check img1 right here");
    assert_eq!(edit.pills().collect::<Vec<_>>(), vec![(6..10, "img:1")]);

    // Move to the start of the line.
    let moved = edit.move_pill(6..10, 0).expect("moved to start");
    assert_eq!(edit.text, "img1 Check right here");
    assert_eq!(edit.pills().collect::<Vec<_>>(), vec![(moved, "img:1")]);
}

#[test]
fn move_pill_between_words_works_from_either_side_of_space() {
    let mut edit = TextEdit::new("").rich();
    edit.insert_pill("img:1", "img1");
    edit.insert(" hello world");
    assert_eq!(edit.text, "img1 hello world");

    // Target before the space between hello and world ("hello| world").
    let moved = edit.move_pill(0..4, 10).expect("moved before space");
    assert_eq!(edit.text, "hello img1 world");
    assert_eq!(edit.pills().collect::<Vec<_>>(), vec![(moved, "img:1")]);

    edit.undo();
    assert_eq!(edit.text, "img1 hello world");

    // Target after the space between hello and world ("hello |world").
    let moved = edit.move_pill(0..4, 11).expect("moved after space");
    assert_eq!(edit.text, "hello img1 world");
    assert_eq!(edit.pills().collect::<Vec<_>>(), vec![(moved, "img:1")]);
}

#[test]
fn move_pill_past_another_pill_preserves_both_and_snaps_outside_target() {
    let mut edit = TextEdit::new("Compare ").rich();
    edit.insert_pill("img:1", "one");
    edit.insert(" and ");
    edit.insert_pill("img:2", "two");
    edit.insert(" now");
    assert_eq!(edit.text, "Compare one and two now");

    // Target inside the right half of "two" (16..19): snaps to 19 (after "two").
    let moved = edit.move_pill(8..11, 18).expect("moved past second pill");
    assert_eq!(edit.text, "Compare and two one now");
    let pills: Vec<_> = edit
        .pills()
        .map(|(r, id)| (edit.text[r].to_owned(), id.to_owned()))
        .collect();
    assert_eq!(
        pills,
        vec![
            ("two".to_owned(), "img:2".to_owned()),
            ("one".to_owned(), "img:1".to_owned())
        ]
    );
    assert_eq!(&edit.text[moved], "one");
}

#[test]
fn move_pill_to_same_spot_or_adjacent_space_is_noop() {
    let mut edit = TextEdit::new("a ").rich();
    edit.insert_pill("p:1", "chip");
    edit.insert(" b");
    assert_eq!(edit.text, "a chip b");

    for to in [1, 2, 4, 6, 7] {
        assert_eq!(
            edit.move_pill(2..6, to),
            None,
            "target {to} should be no-op"
        );
    }
    assert_eq!(edit.text, "a chip b");
}

#[test]
fn move_pill_preserves_surrounding_marks_and_rejects_code_blocks() {
    let mut edit = TextEdit::new("bold ").rich();
    edit.set_selection(0, 4);
    edit.set_mark(Mark::Bold);
    edit.set_caret(edit.text.len());
    edit.insert_pill("p:1", "chip");
    edit.insert("\ncode");
    edit.set_caret(edit.text.len());
    edit.set_block(Block::Code);

    // Dropping onto a code block line is a no-op so the pill isn't stripped.
    let pill = edit.pills().next().unwrap().0;
    assert_eq!(edit.move_pill(pill.clone(), edit.text.len()), None);

    // Moving before "bold" keeps the bold mark intact.
    let moved = edit.move_pill(pill, 0).expect("moved before bold");
    assert_eq!(edit.text, "chip bold\ncode");
    assert_eq!(edit.pills().collect::<Vec<_>>(), vec![(moved, "p:1")]);
    assert!(
        edit.marks()
            .iter()
            .any(|m| m.mark == Mark::Bold && &edit.text[m.range()] == "bold")
    );
}
