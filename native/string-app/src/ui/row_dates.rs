//! Keep just the visible rows' text. On Windows even converting one local
//! date can query the time zone rules for that year. The next second always
//! refreshes the labels, including after midnight or a clock change.
use chrono::{DateTime, Datelike, Local, NaiveDate, Utc};
use std::{cell::RefCell, sync::Arc};

#[derive(Copy, Clone, PartialEq)]
pub(crate) enum Detail {
    Song(i64),
    Playlist(i64),
    Plays(Option<u64>),
}

struct Cell {
    key: Detail,
    text: Arc<str>,
}

struct Labels {
    second: i64,
    today: NaiveDate,
    slots: [Option<Cell>; 64],
}

thread_local! {
    static LABELS: RefCell<Option<Labels>> = const { RefCell::new(None) };
}

/// The colour of a row's date: read on a chosen row too, which is lighter than the page.
pub(crate) fn ink(pal: &crate::theme::themes::Palette) -> egui::Color32 {
    pal.muted
}

impl Detail {
    pub fn text(self, row: usize) -> Arc<str> {
        self.at(row, Utc::now())
    }

    fn at(self, row: usize, now: DateTime<Utc>) -> Arc<str> {
        LABELS.with_borrow_mut(|saved| {
            let second = now.timestamp();
            if saved.as_ref().is_none_or(|labels| labels.second != second) {
                *saved = Some(Labels {
                    second,
                    today: now.with_timezone(&Local).date_naive(),
                    slots: [const { None }; 64],
                });
            }
            let labels = saved.as_mut().unwrap();
            let slot = &mut labels.slots[row % 64];
            if let Some(cell) = slot
                && cell.key == self
            {
                return cell.text.clone();
            }
            let text = self.format(labels.today);
            *slot = Some(Cell {
                key: self,
                text: text.clone(),
            });
            text
        })
    }

    fn format(self, today: NaiveDate) -> Arc<str> {
        let ms = match self {
            Self::Plays(Some(n)) => {
                return format!("{n} play{}", if n == 1 { "" } else { "s" }).into();
            }
            Self::Plays(None) => return "".into(),
            Self::Playlist(ms) | Self::Song(ms) => ms,
        };
        let Some(t) = DateTime::from_timestamp_millis(ms).filter(|_| ms > 0) else {
            return "".into();
        };
        let day = t.with_timezone(&Local).date_naive();
        match (today - day).num_days() {
            0 => "Today".into(),
            1 => "Yesterday".into(),
            _ if matches!(self, Self::Song(_)) => day.format("%Y-%m-%d").to_string().into(),
            ..0 => "Today".into(),
            d @ 2..7 => format!("{d} days ago").into(),
            _ if day.year() == today.year() => day.format("%b %-d").to_string().into(),
            _ => day.format("%b %-d, %Y").to_string().into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    #[test]
    fn rows_follow_local_midnight_time_reversal_and_style() {
        let midnight = Local
            .with_ymd_and_hms(2026, 1, 1, 0, 0, 0)
            .unwrap()
            .to_utc();
        let before = midnight - Duration::milliseconds(1);
        let day = Detail::Playlist(before.timestamp_millis());
        let first = day.at(4, before);
        assert_eq!(&*first, "Today");
        assert!(Arc::ptr_eq(&first, &day.at(4, before)));
        assert_eq!(&*day.at(4, midnight), "Yesterday");
        assert_eq!(&*day.at(4, before), "Today");
        let now = midnight + Duration::days(2);
        assert_eq!(&*day.at(4, now), "3 days ago");
        assert_eq!(
            &*Detail::Song(before.timestamp_millis()).at(4, now),
            "2025-12-31"
        );
        assert_eq!(&*day.at(4, midnight + Duration::days(8)), "Dec 31, 2025");
        assert_eq!(
            &*Detail::Playlist(midnight.timestamp_millis()).at(4, midnight + Duration::days(8)),
            "Jan 1"
        );
        assert_eq!(
            &*Detail::Song(now.timestamp_millis()).at(4, before),
            "2026-01-03"
        );
        assert_eq!(
            &*Detail::Playlist(now.timestamp_millis()).at(4, before),
            "Today"
        );
    }

    #[test]
    fn reused_row_never_inherits_another_songs_date_or_count() {
        let now = Utc::now();
        for row in [1, 65, 1] {
            assert_eq!(&*Detail::Song(0).at(row, now), "");
            assert_eq!(&*Detail::Playlist(i64::MAX).at(row, now), "");
            assert_eq!(&*Detail::Song(now.timestamp_millis()).at(row, now), "Today");
            assert_eq!(&*Detail::Plays(Some(1)).at(row, now), "1 play");
            assert_eq!(&*Detail::Plays(Some(2)).at(row, now), "2 plays");
            assert_eq!(&*Detail::Plays(None).at(row, now), "");
        }
    }
}
