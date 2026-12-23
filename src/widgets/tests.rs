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
