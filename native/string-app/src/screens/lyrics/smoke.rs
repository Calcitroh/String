use super::*;
use crate::{smoke::Case, ui::covers::Size};
use serde_json::json;

fn cue(v: &mut View<'_>, title: &str, at: f64) {
    cue_to(v, title, at, true);
}
fn cue_to(v: &mut View<'_>, title: &str, at: f64, play: bool) {
    let ids = v.s.models.songs.clone();
    if let Some(i) = ids
        .iter()
        .position(|id| v.s.models.by_id[id].title.as_ref() == title)
    {
        v.s.state.queue.play_ids(
            &ids,
            i as isize,
            json!({"kind":"songs","name":"All songs"}),
            &v.s.models.catalog,
        );
        v.s.load_current(v.player, play, at);
        v.views.overlay = Some(Overlay::Lyrics);
    }
}
fn shift(v: &mut View<'_>, title: &str, seconds: f64) {
    let id =
        v.s.models
            .by_id
            .values()
            .find(|s| s.title.as_ref() == title)
            .map(|s| s.id.clone());
    if let Some(id) = id {
        timing::set(v.s, &id, seconds);
    }
}
fn ready(v: &mut View<'_>, source: Source, synced: bool) -> bool {
    let art = v.s.current().is_some_and(|s| {
        v.covers
            .get(&s.cover, Size::Large, v.mono.then_some(v.tint))
            .is_some()
    });
    art && v
        .views
        .lyrics
        .as_ref()
        .and_then(|s| s.page.as_ref())
        .is_some_and(|p| {
            Some(p.id.as_str()) == v.s.state.queue.current()
                && p.lookup.is_none()
                && p.found
                    .as_ref()
                    .is_some_and(|r| r.source == source && r.synced == synced)
        })
}
static MODELS: std::sync::Mutex<Option<Receiver<()>>> = std::sync::Mutex::new(None);
pub const CASES: &[Case] = &[
    Case {
        name: "15-lyrics-synced",
        prepare: |v| {
            v.s.set_setting("lyricsOnline", serde_json::Value::Null);
            v.s.set_setting("translate", false.into());
            cue(v, "Low Tide", 5.4);
        },
        ready: |v| {
            ready(v, Source::File, true) && v.st.playing && (5.4..8.).contains(&v.st.position)
        },
    },
    // Low Tide's lines are at 1, 3, 5, 8 and 12 s. Paused at 8.2 s and a second later, the five-second line is lit.
    Case {
        name: "15a-lyrics-timing",
        prepare: |v| {
            shift(v, "Low Tide", 1.);
            cue_to(v, "Low Tide", 8.2, false);
        },
        ready: |v| {
            let at = v.st.position;
            ready(v, Source::File, true)
                && !v.st.playing
                && (8.1..8.3).contains(&at)
                && v.views
                    .lyrics
                    .as_ref()
                    .and_then(|s| s.page.as_ref())
                    .is_some_and(|p| {
                        let lines = &p.found.as_ref().unwrap().lines;
                        lines::lit(lines, at, 0.) == Some(3)
                            && lines::lit(lines, at, 1.) == Some(2)
                            && p.scroll.active == Some(2)
                    })
        },
    },
    Case {
        name: "15b-lyrics-plain",
        prepare: |v| {
            shift(v, "Low Tide", 0.);
            cue(v, "Northern Static", 0.);
        },
        ready: |v| ready(v, Source::File, false),
    },
    Case {
        name: "16-lyrics-ask",
        prepare: |v| cue(v, "Glass Orbit", 2.4),
        ready: |v| ready(v, Source::None, false) && v.s.setting("lyricsOnline").is_null(),
    },
    Case {
        name: "17-lyrics-online",
        prepare: |v| v.s.set_setting("lyricsOnline", true.into()),
        ready: |v| ready(v, Source::Lrclib, true),
    },
    Case {
        name: "17b-translation-models",
        prepare: |v| {
            v.go(crate::route::Route::Settings);
            let (send, recv) = crossbeam_channel::bounded(1);
            *MODELS.lock().unwrap() = Some(recv);
            std::thread::spawn(move || {
                if crate::services::get()
                    .translation_models()
                    .is_ok_and(|models| models == ["fake-translator:1b"])
                {
                    let _ = send.send(());
                }
            });
        },
        ready: |_| {
            MODELS
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|rx| !rx.is_empty())
        },
    },
    Case {
        name: "17c-translation-away",
        prepare: |v| {
            v.s.set_setting("translate", true.into());
            cue(v, "Low Tide", 5.4);
        },
        ready: |v| {
            let Some(state) = &v.views.lyrics else {
                return false;
            };
            if v.views.overlay == Some(Overlay::Lyrics)
                && state.translator.status.starts_with("Translating into")
            {
                v.views.overlay = Some(Overlay::Record);
                return false;
            }
            v.views.overlay == Some(Overlay::Record)
                && state.page.is_none()
                && state
                    .translator
                    .status
                    .starts_with("Translated into English")
        },
    },
    Case {
        name: "18-lyrics-translated",
        prepare: |v| {
            v.s.set_setting("translate", true.into());
            cue(v, "Low Tide", 5.4);
        },
        ready: |v| {
            ready(v, Source::File, true)
                && v.views.lyrics.as_ref().is_some_and(|s| {
                    s.translator.status.starts_with("Translated into English")
                        && s.translator.rows.len() == 5
                        && s.translator
                            .rows
                            .iter()
                            .flatten()
                            .filter(|r| r.starts_with("[EN]"))
                            .count()
                            == 5
                })
        },
    },
];
