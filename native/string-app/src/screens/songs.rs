use super::{
    detail, home,
    library::{self, count, duration},
};
use crate::{
    ui::{self, songs::Columns},
    view::View,
};
use egui::{Rect, Ui, Vec2, pos2, vec2};
pub fn show(ui: &mut Ui, v: &mut View<'_>) {
    if home::empty(ui, v) {
        return;
    }
    let all = v.s.models.songs.clone();
    let field_width = if ui.available_width() < 690. {
        148.
    } else {
        220.
    };
    let r = library::title_bar(
        ui,
        "Songs",
        &format!(
            "{} · {}",
            count(all.len(), "song"),
            duration(v.s.models.duration)
        ),
        field_width + 111.,
    );
    // The play button is taller than the title's row: it reaches up into the empty strip above the page.
    let mut row = ui.new_child(egui::UiBuilder::new().id_salt("songs buttons").max_rect(r));
    row.set_clip_rect(r.expand2(vec2(29., 44.)));
    let bar = &mut row;
    let field = ui::area(
        r.right() - field_width - 111.,
        r.center().y - 16.,
        field_width,
        32.,
    );
    detail::filter(bar, v, field, "Filter songs");
    let ids = library::filtered(ui, v, &all);
    if ui::icon_btn(
        bar,
        ui::area(r.right() - 91., r.center().y - 15., 30., 30.),
        "shuffle",
        "Shuffle",
        false,
        v.tint,
    )
    .clicked()
    {
        library::play(
            v,
            &ids,
            v.context(),
            true,
            !v.views.filter.trim().is_empty(),
        );
    }
    let is_filtered = !v.views.filter.trim().is_empty();
    let playing = !is_filtered && v.st.playing && library::page_is_now(v, &v.views.history.current);
    if ui::play_big(
        bar,
        Rect::from_center_size(pos2(r.right() - 24., r.center().y), Vec2::splat(48.)),
        playing,
        v.tint,
    )
    .clicked()
    {
        library::play(v, &ids, v.context(), false, is_filtered);
    }
    ui.add_space(54.);
    if let Some(id) = v.views.reveal_id.take()
        && let Some(i) = ids.iter().position(|s| s == &id)
    {
        v.views.selection.display(&ids, None);
        v.views.selection.choose(i, false, false);
        v.views.selection.reveal = Some(i);
    }
    super::track_rows(ui, v, &ids, None, Columns::Added);
    if ids.is_empty() {
        library::note(ui, "No songs match");
    }
}
