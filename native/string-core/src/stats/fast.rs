//! Read the regular v1 dictionaries one row at a time. The general document
//! decoder remains the fallback for missing fields, older versions and repairs.
use super::*;
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};

#[derive(Deserialize)]
struct History {
    v: u32,
    artists: Vec<Arc<str>>,
    tracks: Vec<Arc<SavedTrack>>,
    days: Days,
    #[serde(flatten)]
    extra: Fields,
}

impl<'de> Deserialize<'de> for SavedTrack {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Song;
        impl<'de> Visitor<'de> for Song {
            type Value = SavedTrack;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a saved song")
            }
            fn visit_seq<M: SeqAccess<'de>>(self, mut row: M) -> Result<SavedTrack, M::Error> {
                let mut name = || {
                    row.next_element::<Value>()
                        .map(|v| v.map(string).unwrap_or_default())
                };
                let names = Track(name()?, name()?, name()?);
                let extra = match row.next_element::<Value>()? {
                    None => Cells::Other(Box::default()),
                    Some(first) => match row.next_element::<Value>()? {
                        None => match first {
                            Value::String(album) => Cells::Album(album.into()),
                            cell => Cells::Other(Box::new([cell])),
                        },
                        Some(next) => {
                            let mut rest = vec![first, next];
                            while let Some(cell) = row.next_element()? {
                                rest.push(cell);
                            }
                            Cells::Other(rest.into())
                        }
                    },
                };
                Ok(SavedTrack { names, extra })
            }
        }
        d.deserialize_seq(Song)
    }
}

type Scratch = Vec<(usize, f64)>;

// Each day has two small maps. Share a single work buffer across all of them.
// The only allocation for an ordinary map is the slice the day keeps.
struct Totals<'a>(&'a mut Scratch);
impl<'de> DeserializeSeed<'de> for Totals<'_> {
    type Value = Seconds;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Seconds, D::Error> {
        d.deserialize_map(self)
    }
}
impl<'de> Visitor<'de> for Totals<'_> {
    type Value = Seconds;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a dictionary of listening seconds")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Seconds, M::Error> {
        let rows = self.0;
        rows.clear();
        while let Some(key) = map.next_key::<&str>()? {
            if !key.starts_with('+')
                && (key.len() == 1 || !key.starts_with('0'))
                && let Ok(index) = key.parse::<usize>()
            {
                rows.push((index, map.next_value()?));
                continue;
            }
            // Older files can name one slot in several ways. Use the full
            // reader's text-key ordering for "01"/"1" and invalid entries.
            if key.starts_with("$serde_json::private::") {
                return Err(M::Error::custom("use the general JSON reader"));
            }
            let mut fields: Fields = rows
                .iter()
                .map(|(i, x)| (i.to_string(), Value::from(*x)))
                .collect();
            fields.insert(key.into(), map.next_value()?);
            while let Some((key, value)) = map.next_entry::<String, Value>()? {
                fields.insert(key, value);
            }
            return Ok(seconds(Value::Object(fields), usize::MAX));
        }
        Ok(Seconds::from_scratch(rows))
    }
}

struct Hours([f64; 24]);
impl<'de> Deserialize<'de> for Hours {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Read;
        impl<'de> Visitor<'de> for Read {
            type Value = Hours;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("listening seconds by hour")
            }
            fn visit_seq<M: SeqAccess<'de>>(self, mut row: M) -> Result<Hours, M::Error> {
                let mut hours = [0.; 24];
                for hour in &mut hours {
                    let Some(s) = row.next_element()? else {
                        return Ok(Hours(hours));
                    };
                    *hour = s;
                }
                while row.next_element::<f64>()?.is_some() {}
                Ok(Hours(hours))
            }
        }
        d.deserialize_seq(Read)
    }
}

struct ReadDay<'a>(&'a mut Scratch);
impl<'de> DeserializeSeed<'de> for ReadDay<'_> {
    type Value = Day;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Day, D::Error> {
        d.deserialize_map(self)
    }
}
impl<'de> Visitor<'de> for ReadDay<'_> {
    type Value = Day;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a day of listening")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Day, M::Error> {
        let mut s = 0.;
        let mut h = [0.; 24];
        let (mut t, mut a, mut p) = (None, None, None);
        let mut extra = Fields::default();
        while let Some(key) = map.next_key::<&str>()? {
            match key {
                "s" => s = map.next_value()?,
                "p" => p = map.next_value()?,
                "h" => h = map.next_value::<Hours>()?.0,
                "t" => t = Some(map.next_value_seed(Totals(self.0))?),
                "a" => a = Some(map.next_value_seed(Totals(self.0))?),
                _ if key.starts_with("$serde_json::private::") => {
                    return Err(M::Error::custom("use the general JSON reader"));
                }
                _ => {
                    extra.insert(key.into(), map.next_value()?);
                }
            }
        }
        Ok(Day {
            s,
            h,
            p,
            sp: 0.,
            extra,
            t: t.unwrap_or_default(),
            a: a.unwrap_or_default(),
        })
    }
}

impl<'de> Deserialize<'de> for Days {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Rows;
        impl<'de> Visitor<'de> for Rows {
            type Value = Days;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("listening history by date")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Days, M::Error> {
                let mut days = Days::default();
                let mut scratch = Vec::new();
                while let Some(key) = map.next_key::<&str>()? {
                    if key.starts_with("$serde_json::private::") {
                        return Err(M::Error::custom("use the general JSON reader"));
                    }
                    if let Some(date) = saved_date(key) {
                        let row = map.next_value_seed(ReadDay(&mut scratch))?;
                        days.dated.insert(date, Arc::new(row));
                    } else {
                        days.other.insert(key.into(), map.next_value()?);
                    }
                }
                Ok(days)
            }
        }
        d.deserialize_map(Rows)
    }
}

pub(super) fn read(json: &[u8]) -> Option<Listening> {
    if json.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return None;
    }
    let mut h: History = serde_json::from_slice(json).ok()?;
    if h.v != 1
        || h.extra
            .keys()
            .any(|k| k.starts_with("$serde_json::private::"))
    {
        return None;
    }
    // Days can precede tracks. Dictionary positions (including empty ones)
    // only become known after the last field.
    for day in h.days.dated.values_mut() {
        let day = Arc::get_mut(day)?;
        day.a.keep_below(h.artists.len());
        day.t.keep_below(h.tracks.len());
    }
    Some(finish(h.tracks, h.artists, h.days, h.extra))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare(json: &str) {
        let fast = read(json.as_bytes()).unwrap();
        let slow: Listening = serde_json::from_str(json).unwrap();
        assert_eq!(
            serde_json::to_vec(&fast).unwrap(),
            serde_json::to_vec(&slow).unwrap()
        );
    }

    #[test]
    fn saved_dates_must_be_exact_round_trips() {
        for year in [-12000, -33, -1, 0, 1, 999, 1999, 2026, 9999, 12000] {
            let d = NaiveDate::from_ymd_opt(year, 1, 9).unwrap();
            assert_eq!(saved_date(&d.to_string()), Some(d));
        }
        for text in [
            "23-2-3",
            "2026-01-1",
            "2026-1-01",
            "+2026-01-01",
            "2026-02-29",
            " 2025-1-01",
        ] {
            assert!(saved_date(text).is_none());
        }
    }

    #[test]
    fn ordinary_and_old_spellings_match_the_full_document_reader() {
        for totals in [
            r#"{"0":0.10000000000000001,"10":73,"1":-0.0,"2":1.25,"1":-4.25}"#,
            r#"{"01":2.5,"1":-0.0,"2":2,"+2":3,"0":1,"00":12,"2":13}"#,
            r#"{"1":7,"02":2.5,"01":3.5,"+0":4,"-1":7,"1":25,"2":3}"#,
            r#"{"01":null,"0":false,"2":[12],"bad":2,"99999999999999999999999":7}"#,
            r#"{"1":9223372036854775808,"2":18446744073709551615,"0":5e-324}"#,
        ] {
            compare(&format!(
                r#"{{
                "days":{{
                    "2025-02-03":{{"s":0.1,"h":[1,0.25],"a":{totals},"t":{totals},
                                  "p":-0.0,"future":{{"a":[true,"ok"]}}}},
                    "2025-02-04":{{"h":[0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25]}},
                    "2025-02-05":{{"s":10}},"2025-02-05":{{"s":7}},
                    "2025-2-5":{{"other":42}}, "unknown": [true,2]
                }},
                "tracks":[[],["a"],["b","B"],["c","C","z","Record"],["d","",1,null,{{"more":true}}],["e","","",null]],
                "artists":["","az","az"],"v":1,"other":{{"test":1}}
            }}"#
            ));
        }
    }

    #[test]
    fn irregular_legacy_rows_can_use_the_full_document_reader() {
        for row in [
            r#"{"t":{"1":null}}"#,
            r#"{"s":false}"#,
            r#"{"a":[]}"#,
            r#"{"h":[1,null,""]}"#,
            "false",
        ] {
            let doc =
                format!(r#"{{"v":1,"tracks":[],"artists":[],"days":{{"2026-01-01":{row}}}}}"#);
            let fast = read(doc.as_bytes());
            let slow: Listening = serde_json::from_str(&doc).unwrap();
            if let Some(fast) = fast {
                assert_eq!(
                    serde_json::to_vec(&fast).unwrap(),
                    serde_json::to_vec(&slow).unwrap()
                );
            }
        }
    }
}
