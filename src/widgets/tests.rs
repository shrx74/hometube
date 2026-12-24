use super::*;

#[test]
fn edges_that_pass_each_other_are_survived() {
    assert_eq!(between(5.0, 0.0, 10.0), 5.0);
    assert_eq!(between(-5.0, 0.0, 10.0), 0.0);
    assert_eq!(between(50.0, 0.0, 10.0), 10.0);
    // No room at all: in the middle, wherever it was meant to be.
    assert_eq!(between(5.0, 8.0, 6.0), 7.0);
    assert_eq!(between(f32::NAN, 0.0, 10.0), 0.0);
}

#[test]
fn what_doesnt_fit_beside_the_others_goes_below() {
    let at = |start, widths: &[f32]| flow(start, 100.0, 10.0, widths);
    assert!(at(Pos2::ZERO, &[]).is_empty());
    let start = pos2(5.0, 7.0);
    assert_eq!(
        at(start, &[50.0, 40.0, 1.0]),
        [start, pos2(65.0, 7.0), pos2(5.0, 47.0)]
    );
    // One that is wider than everything has a row for itself, but no empty one before it.
    assert_eq!(
        at(start, &[300.0, 300.0, 20.0]),
        [start, pos2(5.0, 47.0), pos2(5.0, 87.0)]
    );
}

/// Draws a page moved up by `by` with `draw` and says which ids its things got.
fn page(ctx: &egui::Context, by: f32, draw: &dyn Fn(&mut Ui) -> Vec<Id>) -> Vec<Id> {
    let mut ids = Vec::new();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        let all = Rect::from_min_size(pos2(0.0, 96.3 - by), vec2(900.0, 9000.0));
        let mut page = ui.new_child(egui::UiBuilder::new().max_rect(all).id_salt("page"));
        ids = draw(&mut page);
    });
    out.textures_delta.clear();
    ids
}

#[test]
fn a_gliding_page_keeps_its_things_the_same() {
    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let pal = Pal::new(true);
    let draw = |ui: &mut Ui| {
        let mut ids = Vec::new();
        // The same video twice, each with buttons of the same name.
        for _ in 0..2 {
            let (r, _) = ui.allocate_exact_size(vec2(800.0, 154.375), Sense::hover());
            ids.push(hit_one_of(ui, r, ("row", "same video")).id);
            ids.push(icon_button(ui, r.center(), ICON_ADD, &pal, "Add").id);
            ids.push(pill(ui, r.min, None, "Rename", Tone::Soft, &pal).id);
        }
        ids
    };
    let before = page(&ctx, 0.0, &draw);
    let all: std::collections::HashSet<_> = before.iter().collect();
    assert_eq!(all.len(), 6, "each has an id of its own");
    // Small and large steps, as a page makes them while it glides.
    let mut by = 0.0;
    for step in [0.37, 1.013, 17.9, 63.21, 40.007, 8.3, 0.011] {
        by += step;
        assert_eq!(page(&ctx, by, &draw), before, "moved by {by}");
    }
}

#[test]
fn hidden_view_counts_stay_hidden_except_for_files() {
    let mut v = Video {
        id: "dQw4w9WgXcQ".into(),
        views: Some(1_200),
        ..Default::default()
    };
    assert_eq!(shown_views(&v, false), "1.2K views");
    assert_eq!(shown_views(&v, true), "");
    v.id = format!("{}/tmp/a.mp4", crate::downloads::FILE);
    assert_eq!(shown_views(&v, true), "1.2K views");
}

/// A list of 300 things in a page that is scrolled to `at`, with these keys pressed. Says which of
/// them are drawn where, and which one the keyboard has chosen.
fn long_page(
    ctx: &egui::Context,
    keys: &[egui::Key],
    at: f32,
    heights: &[f32],
) -> (Vec<(usize, Rect)>, Option<usize>, f32) {
    let view = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0));
    let events = keys.iter().map(|key| egui::Event::Key {
        key: *key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    });
    let input = egui::RawInput {
        screen_rect: Some(view),
        events: events.collect(),
        ..Default::default()
    };
    let (mut drawn, mut chosen, mut tall) = (Vec::new(), None, 0.0);
    let mut out = ctx.run_ui(input, |ui| {
        drawn.clear();
        let shown = egui::ScrollArea::vertical()
            .vertical_scroll_offset(at)
            .auto_shrink(false)
            .show(ui, |ui| {
                hit(ui, Rect::from_min_size(view.min, vec2(9.0, 9.0)), "above");
                ui.add_space(33.3);
                long_list(ui, heights, |ui, i| {
                    let size = vec2(ui.available_width(), heights[i]);
                    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                    drawn.push((i, r));
                    let r = hit(ui, r, ("thing", i));
                    if r.has_focus() {
                        chosen = Some(i);
                    }
                    Some(r)
                });
            });
        tall = shown.content_size.y;
        hit(ui, Rect::from_min_size(view.max, vec2(9.0, 9.0)), "below");
    });
    out.textures_delta.clear();
    (drawn, chosen, tall)
}

fn long_context() -> egui::Context {
    let ctx = egui::Context::default();
    install_fonts(&ctx);
    crate::theme::apply(&ctx, &Pal::new(true));
    ctx
}

#[test]
fn a_long_list_looks_as_if_all_of_it_were_drawn() {
    let ctx = long_context();
    let heights: Vec<f32> = (0..300)
        .map(|i| if i % 7 == 0 { 56.0 } else { 154.375 })
        .collect();
    let whole: f32 = heights.iter().sum();
    // With a screen reader all of it is there.
    ctx.enable_accesskit();
    long_page(&ctx, &[], 0.0, &heights);
    let everything = |at| long_page(&ctx, &[], at, &heights);
    let steps = [0.0, 0.4, 511.7, 9_000.03, 20_123.456, whole - 390.0];
    let full: Vec<_> = steps.map(everything).into();
    ctx.disable_accesskit();
    for (at, (full, _, tall)) in steps.into_iter().zip(full) {
        assert_eq!(full.len(), 300);
        let (some, _, height) = long_page(&ctx, &[], at, &heights);
        assert!(some.len() < 20, "{} at {at}", some.len());
        assert_eq!(height, tall, "the bar beside the page stays the same");
        let on_screen = |r: &Rect| r.max.y >= 0.0 && r.min.y <= 400.0;
        for (i, r) in full {
            match some.iter().find(|s| s.0 == i) {
                Some(s) => assert_eq!(s.1, r, "{i} at {at}"),
                None => assert!(!on_screen(&r), "{i} is missing at {at}"),
            }
        }
    }
}

#[test]
fn the_keyboard_walks_through_a_long_list_without_gaps() {
    let ctx = long_context();
    let heights = [90.0; 300];
    // The page doesn't move along here, so all but the first few are out of sight.
    let press = |key: Option<egui::Key>| long_page(&ctx, key.as_slice(), 0.0, &heights).1;
    press(None);
    press(Some(egui::Key::Tab));
    for i in 0..300 {
        press(Some(egui::Key::Tab));
        assert_eq!(press(None), Some(i));
    }
    press(Some(egui::Key::Tab));
    assert_eq!(press(None), None, "what comes after the list");
    // Scrolling far away doesn't take the choice away.
    for _ in 0..42 {
        press(Some(egui::Key::Tab));
    }
    let chosen = press(None);
    assert!(chosen.is_some());
    for at in [9_000.0, 26_000.0, 0.0] {
        assert_eq!(long_page(&ctx, &[], at, &heights).1, chosen);
    }
}

#[test]
fn a_short_list_or_none_is_drawn_whole() {
    let ctx = long_context();
    for n in 0..4 {
        let (drawn, _, _) = long_page(&ctx, &[], 0.0, &vec![4_000.0; n]);
        assert_eq!(drawn.len(), n);
    }
}

/// Parts of a key are tried one after the other. An imported file must not add one of its own.
#[test]
fn a_channels_picture_is_asked_for_in_one_place_only() {
    let id = "UCaaaaaaaaaaaaaaaaaaaaaa";
    let own = "https://yt3.ggpht.com/a";
    assert_eq!(face_key(own, id), format!("{own}|@{id}"));
    assert_eq!(face_key("", id), format!("@{id}"));
    assert_eq!(face_key(own, ""), own);
    assert_eq!(face_key("", &format!("{id}|http://stranger.invalid/a")), "");
    let two = format!("{own}|http://stranger.invalid/a");
    assert_eq!(face_key(&two, id), format!("@{id}"));
    let dearrow = format!("{}?videoID=aaaaaaaaaaa", crate::dearrow::THUMB_CDN);
    assert_eq!(face_key(&dearrow, id), format!("@{id}"));
}
